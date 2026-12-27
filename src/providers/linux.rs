//! Linux sensors, straight from sysfs and procfs.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::{Poll, Provider};
use crate::model::{Category, Kind, Reading};
use crate::util::{read, read_num};

fn sorted_dirs(path: &str) -> Vec<PathBuf> {
    let mut list: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
    list.sort();
    list
}

fn base(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Every chip with a kernel hwmon driver: CPU, board, drives, GPUs, fans.
pub struct Hwmon;

/// (file prefix, kind, divisor, label when the chip gives none)
const CHANNELS: [(&str, Kind, f64, &str); 7] = [
    ("temp", Kind::Temperature, 1e3, "Temperature"),
    ("in", Kind::Voltage, 1e3, "Voltage"),
    ("fan", Kind::Fan, 1.0, "Fan"),
    ("curr", Kind::Current, 1e3, "Current"),
    ("power", Kind::Power, 1e6, "Power"),
    ("freq", Kind::Clock, 1e6, "Clock"),
    ("pwm", Kind::Level, 2.55, "Fan control"),
];

fn hwmon_category(chip: &str) -> Category {
    match chip {
        "coretemp" | "k10temp" | "zenpower" | "k8temp" | "cpu_thermal" | "via_cputemp" => Category::Cpu,
        "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" => Category::Gpu,
        "nvme" | "drivetemp" => Category::Storage,
        "jc42" | "spd5118" | "ee1004" => Category::Memory,
        c if c.contains("wifi") || c.contains("phy") || c.starts_with("ath") || c.starts_with("r8169") => {
            Category::Network
        }
        _ => Category::Board,
    }
}

fn hwmon_title(chip: &str) -> &str {
    match chip {
        "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" => "CPU sensors",
        "drivetemp" => "Drive",
        "nvme" => "NVMe drive",
        c if c.starts_with("pch_") => "Chipset",
        "acpitz" => "ACPI thermal zone",
        "iwlwifi_1" => "Wi-Fi",
        c => c,
    }
}

/// "temp12_input" -> ("temp", "12")
fn channel(file: &str) -> Option<(&str, &str)> {
    let stem = file.strip_suffix("_input").or_else(|| file.strip_suffix("_average")).or_else(|| {
        // pwm files have no suffix.
        file.starts_with("pwm").then_some(file)
    })?;
    let digits = stem.find(|c: char| c.is_ascii_digit())?;
    stem[digits..].bytes().all(|b| b.is_ascii_digit()).then(|| stem.split_at(digits))
}

impl Provider for Hwmon {
    fn poll(&mut self, out: &mut Poll) {
        let mut temperatures = 0;
        for dir in sorted_dirs("/sys/class/hwmon") {
            let Some(chip) = read(dir.join("name")) else { continue };
            // hwmonN numbers change between boots; the parent device does not.
            let parent = fs::canonicalize(dir.join("device")).map(|p| base(&p)).unwrap_or_default();
            if dir.join("device/capacity").exists() || chip.starts_with("ADP") || chip.starts_with("AC") {
                continue; // Batteries and chargers have their own provider.
            }
            let mut device = hwmon_title(&chip).to_string();
            if let Some(model) = read(dir.join("device/model")) {
                device = format!("{device} {model}");
            }
            let category = hwmon_category(&chip);
            let mut files: Vec<String> =
                fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| base(&e.path())).collect();
            files.sort_by_key(|f| (f.trim_end_matches(|c: char| !c.is_ascii_digit()).len(), f.clone()));
            for file in &files {
                let Some((prefix, number)) = channel(file) else { continue };
                if file.ends_with("_average") && files.contains(&format!("{prefix}{number}_input")) {
                    continue;
                }
                let Some(&(_, kind, divisor, fallback)) = CHANNELS.iter().find(|c| c.0 == prefix) else { continue };
                let Some(raw) = read_num(dir.join(file)) else { continue };
                let value = raw / divisor;
                if kind == Kind::Temperature && !(-40.0..200.0).contains(&value) {
                    continue; // An unconnected probe.
                }
                temperatures += usize::from(kind == Kind::Temperature);
                let attribute = |s: &str| dir.join(format!("{prefix}{number}_{s}"));
                let name = read(attribute("label")).unwrap_or_else(|| format!("{fallback} {number}"));
                let limit = ["crit", "cap", "max"].iter().find_map(|s| read_num(attribute(s)));
                let limit =
                    limit.map(|l| l / divisor).filter(|l| *l > 0.0 && (kind != Kind::Temperature || *l < 200.0));
                let id = format!("hwmon/{chip}/{parent}/{prefix}{number}");
                out.readings.push(Reading::new(id, device.clone(), name, category, kind, value).limit(limit));
            }
        }
        if temperatures == 0 {
            thermal_zones(out);
        }
    }
}

/// Single-board computers often have thermal zones and nothing else.
fn thermal_zones(out: &mut Poll) {
    for dir in sorted_dirs("/sys/class/thermal").iter().filter(|d| base(d).starts_with("thermal_zone")) {
        let Some(value) = read_num(dir.join("temp")).map(|t| t / 1000.0) else { continue };
        if !(-40.0..200.0).contains(&value) {
            continue;
        }
        let name = read(dir.join("type")).unwrap_or_else(|| base(dir));
        let category = if name.contains("cpu") || name.contains("x86_pkg") {
            Category::Cpu
        } else if name.contains("gpu") {
            Category::Gpu
        } else {
            Category::Board
        };
        let id = format!("thermal/{}/{name}", base(dir));
        out.readings.push(Reading::new(id, "Thermal zones", name, category, Kind::Temperature, value));
    }
}

/// CPU power from the RAPL energy counters, and thermal throttling events.
pub struct Rapl {
    zones: Vec<Zone>,
    unreadable: bool,
}

struct Zone {
    path: PathBuf,
    id: String,
    name: String,
    wraps_at: f64,
    last: Option<(Instant, f64)>,
}

/// Energy used between two readings of a counter that wraps around.
fn counter_delta(before: f64, after: f64, wraps_at: f64) -> f64 {
    if after >= before { after - before } else { after + wraps_at - before }
}

impl Default for Rapl {
    fn default() -> Self {
        let mut zones = Vec::new();
        let mut unreadable = false;
        // "intel-rapl-mmio" mirrors the same counters. AMD uses the intel-rapl name too.
        for path in sorted_dirs("/sys/class/powercap").into_iter().filter(|d| base(d).starts_with("intel-rapl:")) {
            if fs::read(path.join("energy_uj")).is_err() {
                unreadable = true;
                continue;
            }
            let raw = read(path.join("name")).unwrap_or_default();
            let name = match raw.as_str() {
                "core" => "CPU cores power".into(),
                "uncore" => "Integrated GPU power".into(),
                "dram" => "Memory power".into(),
                "psys" => "Whole platform power".into(),
                n if n.starts_with("package") => "CPU package power".into(),
                n => format!("{n} power"),
            };
            let wraps_at = read_num(path.join("max_energy_range_uj")).unwrap_or(0.0);
            zones.push(Zone { id: format!("rapl/{}", base(&path)), path, name, wraps_at, last: None });
        }
        Self { zones, unreadable }
    }
}

impl Provider for Rapl {
    fn poll(&mut self, out: &mut Poll) {
        for z in &mut self.zones {
            let Some(energy) = read_num(z.path.join("energy_uj")) else { continue };
            let now = Instant::now();
            if let Some((then, before)) = z.last.replace((now, energy)) {
                let watts = counter_delta(before, energy, z.wraps_at) / 1e6 / (now - then).as_secs_f64().max(0.001);
                out.readings.push(Reading::new(
                    z.id.clone(),
                    "CPU sensors",
                    z.name.clone(),
                    Category::Cpu,
                    Kind::Power,
                    watts,
                ));
            }
        }
        if self.unreadable {
            out.notes.push("CPU power needs administrator rights: Linux keeps the energy counters root-only. Start System Monitor as root to see it.".into());
        }
        let (mut core, mut package, mut found) = (0.0, 0.0, false);
        for cpu in sorted_dirs("/sys/devices/system/cpu") {
            let dir = cpu.join("thermal_throttle");
            if let Some(n) = read_num(dir.join("core_throttle_count")) {
                core = f64::max(core, n);
                found = true;
            }
            if let Some(n) = read_num(dir.join("package_throttle_count")) {
                package = f64::max(package, n);
            }
        }
        if found {
            let mut add = |id: &str, name: &str, v| {
                out.readings.push(Reading::new(id, "CPU sensors", name, Category::Cpu, Kind::Count, v));
            };
            add("cpu/throttle-core", "Core throttle events", core);
            add("cpu/throttle-package", "Package throttle events", package);
        }
    }
}

/// Per-drive throughput and busy time.
#[derive(Default)]
pub struct DiskIo {
    last: HashMap<String, (Instant, [f64; 3])>,
}

/// Name, bytes read, bytes written, milliseconds busy.
fn diskstats(text: &str) -> Vec<(&str, [f64; 3])> {
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_ascii_whitespace().collect();
        if f.len() < 13 {
            continue;
        }
        let n = |i: usize| f[i].parse::<f64>().unwrap_or(0.0);
        out.push((f[2], [n(5) * 512.0, n(9) * 512.0, n(12)]));
    }
    out
}

impl Provider for DiskIo {
    fn poll(&mut self, out: &mut Poll) {
        let text = read("/proc/diskstats").unwrap_or_default();
        for (name, now) in diskstats(&text) {
            let block = Path::new("/sys/block").join(name);
            // Only whole physical drives have a device behind them.
            if !block.join("device").exists() || read_num(block.join("size")).unwrap_or(0.0) == 0.0 {
                continue;
            }
            let at = Instant::now();
            let Some((then, before)) = self.last.insert(name.to_string(), (at, now)) else { continue };
            let seconds = (at - then).as_secs_f64().max(0.001);
            let rate = |i: usize| (now[i] - before[i]).max(0.0) / seconds;
            let model = read(block.join("device/model")).unwrap_or_else(|| "Drive".into());
            let mut add = |key: &str, label: &str, kind, value| {
                let id = format!("io/{name}/{key}");
                out.readings.push(Reading::new(id, format!("{model} ({name})"), label, Category::Storage, kind, value));
            };
            add("busy", "Busy", Kind::Load, (rate(2) / 10.0).min(100.0));
            add("read", "Read", Kind::Throughput, rate(0));
            add("write", "Write", Kind::Throughput, rate(1));
        }
    }
}

/// AMD and Intel GPU figures that are not part of hwmon.
pub struct Drm {
    cards: Vec<(PathBuf, String, String)>,
}

impl Default for Drm {
    fn default() -> Self {
        let mut cards = Vec::new();
        for path in sorted_dirs("/sys/class/drm") {
            let name = base(&path);
            if !name.starts_with("card") || name.contains('-') {
                continue;
            }
            let Ok(device) = fs::canonicalize(path.join("device")) else { continue };
            let title = match read(path.join("device/vendor")).as_deref() {
                Some("0x8086") => "Intel GPU",
                Some("0x1002") => "amdgpu",
                _ => continue,
            };
            cards.push((path, title.to_string(), base(&device)));
        }
        Self { cards }
    }
}

impl Provider for Drm {
    fn poll(&mut self, out: &mut Poll) {
        for (path, title, key) in &self.cards {
            let mut add = |id: &str, name: &str, kind, value: Option<f64>, limit: Option<f64>| {
                if let Some(v) = value {
                    let id = format!("drm/{key}/{id}");
                    out.readings.push(Reading::new(id, title.clone(), name, Category::Gpu, kind, v).limit(limit));
                }
            };
            add("load", "Core load", Kind::Load, read_num(path.join("device/gpu_busy_percent")), None);
            let total = read_num(path.join("device/mem_info_vram_total")).filter(|t| *t > 0.0);
            let used = read_num(path.join("device/mem_info_vram_used"));
            add("vram-used", "Memory used", Kind::Data, used, total);
            if let (Some(u), Some(t)) = (used, total) {
                add("vram-percent", "Memory in use", Kind::Level, Some(u / t * 100.0), None);
            }
            let clock = read_num(path.join("gt_act_freq_mhz"));
            add("clock", "Core clock", Kind::Clock, clock, read_num(path.join("gt_max_freq_mhz")));
            let limits = fs::read(path.join("device/gpu_metrics")).ok().and_then(|b| amd_limits(&b));
            let flag = |on: bool| Some(f64::from(u8::from(on)));
            if let Some((heat, power)) = limits {
                add("throttle-thermal", "Throttling: heat", Kind::Count, flag(heat), None);
                add("throttle-power", "Throttling: power", Kind::Count, flag(power), None);
                add("clock", "Core clock", Kind::Clock, amd_clock(path), None);
                continue;
            }
            // Intel only.
            let reason = |names: &[&str]| {
                let read = |n: &&str| read_num(path.join(format!("gt/gt0/throttle_reason_{n}")));
                names.iter().filter_map(read).reduce(f64::max)
            };
            let heat = reason(&["thermal", "prochot", "ratl", "vr_thermalert"]);
            add("throttle-thermal", "Throttling: heat", Kind::Count, heat, None);
            add("throttle-power", "Throttling: power", Kind::Count, reason(&["pl1", "pl2", "pl4", "vr_tdc"]), None);
        }
    }
}

/// Whether heat and power hold an AMD GPU back, from the driver's binary
/// `gpu_metrics`. Only these versions carry reasons that mean the same on every
/// chip. See kgd_pp_interface.h and amdgpu_smu.h in the kernel.
fn amd_limits(metrics: &[u8]) -> Option<(bool, bool)> {
    let at = match metrics.get(2..4)? {
        [1, 3] => 112,
        [2, 2..=4] => 120,
        _ => return None,
    };
    let reasons = u64::from_le_bytes(metrics.get(at..at + 8)?.try_into().ok()?);
    // All ones stand for "not reported".
    (reasons != u64::MAX).then_some((reasons & (0xffff << 32) != 0, reasons & 0x00ff_00ff != 0))
}

/// The line with the star is the clock in use: "2: 2475Mhz *".
fn amd_clock(card: &Path) -> Option<f64> {
    let text = read(card.join("device/pp_dpm_sclk"))?;
    let line = text.lines().find(|l| l.trim_end().ends_with('*'))?;
    line.split_whitespace().nth(1)?.to_lowercase().strip_suffix("mhz")?.parse().ok()
}

/// Faults the hardware reports about itself: machine checks, memory errors
/// found by ECC, and PCI Express link errors.
pub struct Errors {
    memory: Vec<PathBuf>,
    links: Vec<PathBuf>,
}

impl Default for Errors {
    fn default() -> Self {
        let mut memory = sorted_dirs("/sys/devices/system/edac/mc");
        memory.retain(|d| d.join("ce_count").exists());
        let mut links = sorted_dirs("/sys/bus/pci/devices");
        links.retain(|d| d.join("aer_dev_correctable").exists());
        Self { memory, links }
    }
}

/// Total of the line starting with `label`, over all processors.
fn interrupts(text: &str, label: &str) -> Option<f64> {
    let line = text.lines().find_map(|l| l.trim_start().strip_prefix(label)?.strip_prefix(':'))?;
    Some(line.split_whitespace().map_while(|n| n.parse::<f64>().ok()).sum())
}

/// Last number of the TOTAL line in an AER statistics file.
fn aer_total(text: &str) -> f64 {
    let line = text.lines().find(|l| l.starts_with("TOTAL_ERR"));
    line.and_then(|l| l.split_whitespace().last()?.parse().ok()).unwrap_or(0.0)
}

impl Provider for Errors {
    fn poll(&mut self, out: &mut Poll) {
        let mut add = |id: &str, name: &str, n: f64| {
            let id = format!("errors/{id}");
            out.readings.push(Reading::new(id, "Hardware errors", name, Category::Board, Kind::Count, n));
        };
        if let Some(n) = interrupts(&read("/proc/interrupts").unwrap_or_default(), "MCE") {
            add("mce", "Machine check exceptions", n);
        }
        if !self.memory.is_empty() {
            let total = |f: &str| self.memory.iter().filter_map(|d| read_num(d.join(f))).sum();
            add("edac-corrected", "Memory errors, corrected", total("ce_count"));
            add("edac-uncorrected", "Memory errors, not corrected", total("ue_count"));
        }
        if !self.links.is_empty() {
            let total = |f: &str| self.links.iter().filter_map(|d| read(d.join(f))).map(|t| aer_total(&t)).sum::<f64>();
            add("pcie-corrected", "PCI Express errors, corrected", total("aer_dev_correctable"));
            let serious = total("aer_dev_nonfatal") + total("aer_dev_fatal");
            add("pcie-uncorrected", "PCI Express errors, not corrected", serious);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amd_throttle_reasons() {
        let metrics = |version: [u8; 2], at: usize, bits: u64| {
            let mut m = vec![0; at + 8];
            m[2..4].copy_from_slice(&version);
            m[at..].copy_from_slice(&bits.to_le_bytes());
            amd_limits(&m)
        };
        assert_eq!(metrics([1, 3], 112, 1 << 36), Some((true, false)));
        assert_eq!(metrics([1, 3], 112, 1 << 16), Some((false, true)));
        assert_eq!(metrics([2, 3], 120, 0), Some((false, false)));
        assert_eq!(metrics([1, 3], 112, u64::MAX), None);
        assert_eq!(metrics([3, 0], 112, 1), None);
        assert_eq!(amd_limits(&[0, 0, 1, 3]), None);
    }

    #[test]
    fn channel_names() {
        assert_eq!(channel("temp12_input"), Some(("temp", "12")));
        assert_eq!(channel("pwm1"), Some(("pwm", "1")));
        assert_eq!(channel("pwm1_enable"), None);
        assert_eq!(channel("temp1_crit"), None);
        assert_eq!(channel("power1_average"), Some(("power", "1")));
    }

    #[test]
    fn energy_counters_wrap() {
        assert_eq!(counter_delta(10.0, 30.0, 100.0), 20.0);
        assert_eq!(counter_delta(90.0, 5.0, 100.0), 15.0);
    }

    #[test]
    fn error_counters() {
        let text =
            "           CPU0       CPU1\n MCE:          1          2   Machine check exceptions\n MCP:  9  9  polls";
        assert_eq!(interrupts(text, "MCE"), Some(3.0));
        assert_eq!(interrupts(text, "TRM"), None);
        assert_eq!(aer_total("RxErr 4\nBadTLP 1\nTOTAL_ERR_COR 5"), 5.0);
        assert_eq!(aer_total(""), 0.0);
    }

    #[test]
    fn diskstats_columns() {
        let d = diskstats("   8       0 sda 10 0 200 5 20 0 400 9 0 77 14 0 0 0 0\nshort line\n");
        assert_eq!(d, [("sda", [102_400.0, 204_800.0, 77.0])]);
    }
}
