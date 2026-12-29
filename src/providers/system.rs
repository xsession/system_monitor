//! What the operating system reports on every platform.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::Result;
use sysinfo::{CpuRefreshKind, DiskRefreshKind, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, UpdateKind};

use super::{Poll, ProcessInfo, Provider, programs};
use crate::memory::may_end;
use crate::model::{Category, Kind, Reading};

pub struct System {
    sys: sysinfo::System,
    networks: Networks,
    disks: Disks,
    last: Instant,
    last_processes: Option<Instant>,
    /// CPU time of each process so far, in milliseconds, by id and start.
    spent: HashMap<(u32, u64), u64>,
    last_disks: Instant,
    #[cfg(target_os = "linux")]
    containers: programs::Containers,
}

impl System {
    pub fn new() -> Result<Self> {
        let mut sys = sysinfo::System::new()?;
        sys.refresh_cpu_all();
        // The first load figure needs two samples.
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        Ok(Self {
            sys,
            networks: Networks::new_with_refreshed_list()?,
            disks: Disks::new_with_refreshed_list()?,
            last: Instant::now(),
            last_processes: None,
            spent: HashMap::new(),
            last_disks: Instant::now(),
            #[cfg(target_os = "linux")]
            containers: Default::default(),
        })
    }

    fn cpu(&mut self, out: &mut Poll) {
        self.sys.refresh_cpu_specifics(CpuRefreshKind::everything());
        let cpus = self.sys.cpus();
        let Some(first) = cpus.first() else { return };
        let brand = first.brand().trim();
        let device = if brand.is_empty() { "CPU".to_string() } else { brand.to_string() };
        let mut add = |id: String, name: String, kind, value| {
            out.readings.push(Reading::new(id, device.clone(), name, Category::Cpu, kind, value));
        };
        // Android hides the load counters from apps; without them it would read as 0 %.
        let load_known = !cfg!(target_os = "android") || std::fs::read("/proc/stat").is_ok();
        if load_known {
            add("cpu/load".into(), "Total load".into(), Kind::Load, self.sys.global_cpu_usage() as f64);
        }
        let clocks: Vec<f64> = cpus.iter().map(|c| c.frequency() as f64).filter(|f| *f > 0.0).collect();
        if !clocks.is_empty() {
            let average = clocks.iter().sum::<f64>() / clocks.len() as f64;
            add("cpu/clock".into(), "Average clock".into(), Kind::Clock, average);
        }
        for (i, c) in cpus.iter().enumerate().filter(|_| load_known) {
            add(format!("cpu/{i}/load"), format!("Thread {i} load"), Kind::Load, c.usage() as f64);
        }
        for (i, c) in cpus.iter().enumerate().filter(|(_, c)| c.frequency() > 0) {
            add(format!("cpu/{i}/clock"), format!("Thread {i} clock"), Kind::Clock, c.frequency() as f64);
        }
        if !cfg!(windows)
            && let Ok(avg) = sysinfo::System::load_average()
        {
            add("cpu/loadavg".into(), "Load average (1 min)".into(), Kind::Count, avg.one);
        }
        if let Ok(up) = sysinfo::System::uptime() {
            add("system/uptime".into(), "Uptime".into(), Kind::Duration, up as f64);
        }
    }

    fn memory(&mut self, out: &mut Poll) {
        self.sys.refresh_memory();
        let mut add = |id: &str, name: &str, kind, value: f64| {
            out.readings.push(Reading::new(id, "Memory", name, Category::Memory, kind, value));
        };
        let total = self.sys.total_memory() as f64;
        if total > 0.0 {
            let available = self.sys.available_memory() as f64;
            add("memory/used-percent", "In use", Kind::Level, (total - available) / total * 100.0);
            add("memory/used", "Used", Kind::Data, total - available);
            add("memory/available", "Available", Kind::Data, available);
            add("memory/total", "Installed", Kind::Data, total);
        }
        let swap = self.sys.total_swap() as f64;
        if swap > 0.0 {
            let used = self.sys.used_swap() as f64;
            add("memory/swap-percent", "Swap in use", Kind::Level, used / swap * 100.0);
            add("memory/swap-used", "Swap used", Kind::Data, used);
        }
    }

    fn network(&mut self, seconds: f64, out: &mut Poll) {
        self.networks.refresh(true);
        let mut names: Vec<_> = self.networks.keys().cloned().collect();
        names.sort();
        for name in names {
            let n = &self.networks[&name];
            let name = name.to_string_lossy().into_owned();
            let loopback = name == "lo" || name == "lo0" || name.contains("Loopback");
            if loopback || name.starts_with("veth") || n.total_received() + n.total_transmitted() == 0 {
                continue;
            }
            let mut add = |key: &str, label: &str, kind, value: f64| {
                let id = format!("net/{name}/{key}");
                out.readings.push(Reading::new(id, name.clone(), label, Category::Network, kind, value));
            };
            add("down", "Download", Kind::Throughput, n.received() as f64 / seconds);
            add("up", "Upload", Kind::Throughput, n.transmitted() as f64 / seconds);
            add("down-total", "Downloaded", Kind::Data, n.total_received() as f64);
            add("up-total", "Uploaded", Kind::Data, n.total_transmitted() as f64);
            let errors = n.total_errors_on_received() + n.total_errors_on_transmitted();
            add("errors", "Errors", Kind::Count, errors as f64);
        }
    }

    fn disks(&mut self, seconds: f64, out: &mut Poll) {
        // Free space changes slowly; throughput needs every poll. Linux has its
        // own, more detailed source for throughput.
        let io = !cfg!(target_os = "linux");
        if self.last_disks.elapsed() > Duration::from_secs(10) {
            self.last_disks = Instant::now();
            self.disks.refresh(true);
        } else if io {
            self.disks.refresh_specifics(false, DiskRefreshKind::nothing().with_io_usage());
        }
        let mut seen = HashSet::new();
        for d in self.disks.iter() {
            let fs = d.file_system().to_string_lossy().to_lowercase();
            let total = d.total_space() as f64;
            let virtual_fs = matches!(fs.as_str(), "squashfs" | "overlay" | "tmpfs" | "iso9660" | "udf" | "efivarfs");
            // A disc is always full, and nobody can write to it.
            if virtual_fs || d.is_read_only() || total <= 0.0 || !seen.insert(d.name().to_os_string()) {
                continue;
            }
            let mount = d.mount_point().to_string_lossy().into_owned();
            let used = total - d.available_space() as f64;
            let mut add = |key: &str, label: &str, kind, value: f64| {
                let id = format!("disk{mount}/{key}");
                out.readings.push(Reading::new(id, format!("Volume {mount}"), label, Category::Storage, kind, value));
            };
            add("used-percent", "Space in use", Kind::Level, used / total * 100.0);
            add("free", "Free", Kind::Data, total - used);
            if io {
                let usage = d.usage();
                add("read", "Read", Kind::Throughput, usage.read_bytes as f64 / seconds);
                add("write", "Write", Kind::Throughput, usage.written_bytes as f64 / seconds);
            }
        }
    }

    fn processes(&mut self, out: &mut Poll) {
        if self.last_processes.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let seconds = self.last_processes.replace(Instant::now()).map(|t| t.elapsed().as_secs_f64());
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage().without_tasks();
        // A shell can turn into another program, but asking again is only cheap on Linux.
        let kind = kind.with_user(UpdateKind::OnlyIfNotSet).with_cmd(if cfg!(target_os = "linux") {
            UpdateKind::Always
        } else {
            UpdateKind::OnlyIfNotSet
        });
        // Elsewhere the figure is either missing or a misleading zero.
        let kind = if cfg!(any(windows, target_os = "linux")) { kind.with_gpu_usage().with_gpu_memory() } else { kind };
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let threads = self.sys.cpus().len().max(1) as f32;
        let all = self.sys.processes();
        let me = all.get(&sysinfo::Pid::from_u32(std::process::id())).and_then(|p| p.user_id());
        let list = all.values().filter(|p| p.thread_kind().is_none()).map(|p| ProcessInfo {
            pid: p.pid().as_u32(),
            started: p.start_time(),
            own: may_end(p.user_id(), me),
            name: p.name().to_string_lossy().into_owned(),
            runtime: None,
            script: None,
            container: None,
            // The library divides by the time since the CPU was last read, which
            // is more often than the processes are.
            cpu: seconds.map_or(0.0, |s| {
                let before = self.spent.get(&(p.pid().as_u32(), p.start_time())).copied().unwrap_or(0);
                let used = p.accumulated_cpu_time().saturating_sub(before) as f64;
                (used / (s * 1000.0) * 100.0).min(100.0 * f64::from(threads)) as f32 / threads
            }),
            memory: p.memory(),
            private: None,
            swap: None,
            // The first look counts everything since the program started.
            disk: seconds.and_then(|s| {
                let used = p.disk_usage();
                (used.total_read_bytes + used.total_written_bytes > 0)
                    .then(|| (used.read_bytes + used.written_bytes) as f64 / s)
            }),
            // Zero may mean "cannot tell", so only claim what was seen.
            gpu: p.gpu_usage().filter(|g| *g > 0.0),
            gpu_memory: p.gpu_memory().filter(|m| *m > 0),
        });
        let mut list: Vec<ProcessInfo> = list.collect();
        self.spent = all.values().map(|p| ((p.pid().as_u32(), p.start_time()), p.accumulated_cpu_time())).collect();
        let mut workers = Vec::new();
        for (i, p) in list.iter_mut().enumerate() {
            let Some(process) = all.get(&sysinfo::Pid::from_u32(p.pid)) else { continue };
            #[cfg(target_os = "linux")]
            if p.memory > 1 << 20
                && let Ok(text) = std::fs::read_to_string(format!("/proc/{}/status", p.pid))
            {
                (p.private, p.swap) = apart(&text);
            }
            let args: Vec<String> = process.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect();
            let pid = p.pid;
            if programs::describe(p, &args, || programs::folder(pid)) {
                workers.push((i, process.parent().map(|p| p.as_u32())));
            }
        }
        for (i, parent) in workers {
            // The parent may be another helper, which then has no name either.
            let script = list.iter().find(|p| Some(p.pid) == parent).and_then(|p| p.script.clone());
            list[i].script = Some(script.unwrap_or_else(|| "worker".into()));
        }
        #[cfg(target_os = "linux")]
        self.containers.fill(&mut list);
        out.processes = Some(list);
    }
}

/// Memory of its own and memory moved to the drive, from /proc/<pid>/status.
#[cfg(target_os = "linux")]
fn apart(status: &str) -> (Option<u64>, Option<u64>) {
    let get = |name: &str| {
        let line = status.lines().find_map(|l| l.strip_prefix(name))?;
        Some(line.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
    };
    (get("RssAnon:"), get("VmSwap:").filter(|s| *s > 0))
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn one_busy_thread_is_one_thread() {
    let mut child = std::process::Command::new("sh").args(["-c", "while :; do :; done"]).spawn().unwrap();
    let mut system = System::new().unwrap();
    let mut last = None;
    // The CPU is read every second, the processes every three.
    for _ in 0..5 {
        let mut out = Poll::default();
        system.poll(&mut out);
        last = out.processes.or(last);
        std::thread::sleep(Duration::from_millis(1010));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let used = last.unwrap().into_iter().find(|p| p.pid == child.id()).unwrap().cpu;
    let threads = system.sys.cpus().len() as f32;
    assert!((5.0..115.0).contains(&(used * threads)), "{} % of a thread", used * threads);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn tells_own_memory_apart() {
    let text = "Name:\tx\nVmRSS:\t  900 kB\nRssAnon:\t  700 kB\nRssFile:\t  200 kB\nVmSwap:\t  50 kB\n";
    assert_eq!(apart(text), (Some(700 << 10), Some(50 << 10)));
    assert_eq!(apart("Name:\tkthread\nVmSwap:\t 0 kB\n"), (None, None));
}

impl Provider for System {
    fn poll(&mut self, out: &mut Poll) {
        let seconds = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        self.cpu(out);
        self.memory(out);
        self.network(seconds, out);
        self.disks(seconds, out);
        self.processes(out);
    }
}

/// Temperatures from the OS where there is no richer source (macOS, Windows ACPI).
#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[derive(Default)]
pub struct Components {
    list: Option<sysinfo::Components>,
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
impl Provider for Components {
    fn poll(&mut self, out: &mut Poll) {
        if self.list.is_none() {
            self.list = sysinfo::Components::new_with_refreshed_list().ok();
        }
        let Some(list) = &mut self.list else { return };
        list.refresh(false);
        let mut found = false;
        for c in list.iter() {
            let Some(t) = c.temperature().filter(|t| *t > 0.0 && *t < 150.0) else { continue };
            found = true;
            let label = c.label().trim();
            let lower = label.to_lowercase();
            let category = if lower.contains("gpu") {
                Category::Gpu
            } else if lower.contains("cpu") || lower.contains("tdie") || lower.contains("acc") {
                Category::Cpu
            } else if lower.contains("nand") || lower.contains("ssd") {
                Category::Storage
            } else if lower.contains("battery") || lower.contains("gas gauge") {
                Category::Battery
            } else {
                Category::Board
            };
            let id = format!("component/{}", c.id().unwrap_or(label));
            out.readings.push(
                Reading::new(id, "Temperatures", label, category, Kind::Temperature, t as f64)
                    .limit(c.critical().map(f64::from)),
            );
        }
        if cfg!(windows) && !found {
            out.notes.push(
                "Windows does not expose motherboard and CPU temperatures by itself. Run LibreHardwareMonitor \
                 with its web server turned on and they appear here."
                    .into(),
            );
        }
    }
}

#[cfg(not(target_os = "android"))]
#[derive(Default)]
pub struct Battery {
    manager: Option<starship_battery::Manager>,
    failed: bool,
}

#[cfg(not(target_os = "android"))]
impl Provider for Battery {
    fn poll(&mut self, out: &mut Poll) {
        use starship_battery::units::electric_potential::volt;
        use starship_battery::units::energy::watt_hour;
        use starship_battery::units::power::watt;
        use starship_battery::units::ratio::percent;
        use starship_battery::units::thermodynamic_temperature::degree_celsius;
        use starship_battery::units::time::second;

        if self.failed {
            return;
        }
        if self.manager.is_none() {
            self.manager = starship_battery::Manager::new().ok();
        }
        let Some(batteries) = self.manager.as_ref().and_then(|m| m.batteries().ok()) else {
            self.failed = true;
            return;
        };
        for (i, b) in batteries.flatten().enumerate() {
            let device = match (b.vendor(), b.model()) {
                (Some(v), Some(m)) => format!("Battery {} {}", v.trim(), m.trim()),
                (_, Some(m)) => format!("Battery {}", m.trim()),
                _ => format!("Battery {i}"),
            };
            let mut add = |key: &str, name: &str, kind, value: f64| {
                let id = format!("battery/{i}/{key}");
                out.readings.push(Reading::new(id, device.clone(), name, Category::Battery, kind, value));
            };
            add("charge", "Charge", Kind::Level, b.state_of_charge().get::<percent>() as f64);
            add("health", "Health", Kind::Level, b.state_of_health().get::<percent>() as f64);
            add("voltage", "Voltage", Kind::Voltage, b.voltage().get::<volt>() as f64);
            add("rate", &format!("Power ({})", b.state()), Kind::Power, b.energy_rate().get::<watt>() as f64);
            add("energy", "Energy", Kind::Energy, b.energy().get::<watt_hour>() as f64);
            add("full", "Energy when full", Kind::Energy, b.energy_full().get::<watt_hour>() as f64);
            if let Some(t) = b.temperature() {
                add("temperature", "Temperature", Kind::Temperature, t.get::<degree_celsius>() as f64);
            }
            if let Some(c) = b.cycle_count().filter(|c| *c > 0) {
                add("cycles", "Charge cycles", Kind::Count, c as f64);
            }
            if let Some(t) = b.time_to_empty() {
                add("empty", "Time to empty", Kind::Duration, t.get::<second>() as f64);
            }
            if let Some(t) = b.time_to_full() {
                add("to-full", "Time to full", Kind::Duration, t.get::<second>() as f64);
            }
        }
    }
}

/// Hardware errors in the Windows event log. Event 17 is a corrected PCI
/// Express link error, which is far less serious than the rest.
#[cfg(windows)]
pub fn whea(out: &mut Poll) -> bool {
    const SCRIPT: &str = "$e = @(Get-WinEvent -FilterHashtable @{LogName='System'; ProviderName='Microsoft-Windows-WHEA-Logger'} -ErrorAction SilentlyContinue); $l = @($e | Where-Object Id -eq 17).Count; \"$($e.Count - $l) $l\"";
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    let Ok(text) = crate::util::run("powershell.exe", &args, Duration::from_secs(50)) else { return false };
    let counts: Vec<f64> = text.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let names = [("errors/whea", "Hardware errors logged"), ("errors/pcie-corrected", "PCI Express errors, corrected")];
    for ((id, name), n) in names.into_iter().zip(&counts) {
        out.readings.push(Reading::new(id, "Hardware errors", name, Category::Board, Kind::Count, *n));
    }
    counts.len() == 2
}
