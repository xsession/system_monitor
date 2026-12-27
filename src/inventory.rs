//! What this machine is made of. Serial numbers are left out on purpose, so
//! the result can be shared.

use serde::Serialize;
use sysinfo::System;

use crate::model::{Kind, format_value};

#[derive(Debug, Serialize)]
pub struct Section {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

fn section(title: &str, rows: Vec<(&str, Option<String>)>) -> Option<Section> {
    let rows: Vec<_> = rows
        .into_iter()
        .filter_map(|(k, v)| Some((k.to_string(), v?.trim().to_string())))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    (!rows.is_empty()).then(|| Section { title: title.into(), rows })
}

pub fn collect() -> Vec<Section> {
    let bytes = |b: u64| format_value(Kind::Data, b as f64);
    let mut out = Vec::new();
    out.extend(section(
        "System",
        vec![
            ("Computer name", System::host_name().ok()),
            ("Maker", sysinfo::Product::vendor_name().ok()),
            ("Model", sysinfo::Product::version().ok().or_else(|| sysinfo::Product::name().ok())),
            ("Operating system", System::long_os_version().ok()),
            ("Kernel", System::kernel_version().ok()),
            ("Architecture", Some(System::cpu_arch())),
        ],
    ));
    if let Ok(mut sys) = System::new() {
        sys.refresh_cpu_all();
        sys.refresh_memory();
        let cpu = sys.cpus().first();
        out.extend(section(
            "Processor",
            vec![
                ("Model", cpu.map(|c| c.brand().to_string())),
                ("Cores", System::physical_core_count().ok().map(|n| n.to_string())),
                ("Threads", Some(sys.cpus().len().to_string())),
                ("Instruction sets", Some(crate::stress::cpu::instruction_sets().join(", "))),
            ],
        ));
        let swap = Some(sys.total_swap()).filter(|s| *s > 0).map(bytes);
        out.extend(section("Memory", vec![("Installed", Some(bytes(sys.total_memory()))), ("Swap", swap)]));
    }
    if let Ok(board) = sysinfo::Motherboard::new() {
        let rows = vec![("Maker", board.vendor_name()), ("Model", board.name()), ("Version", board.version())];
        out.extend(section("Motherboard", rows));
    }
    platform(&mut out);
    out
}

#[cfg(target_os = "linux")]
fn platform(out: &mut Vec<Section>) {
    use crate::util::{read, read_num};
    let dmi = |f: &str| read(format!("/sys/class/dmi/id/{f}"));
    out.extend(section(
        "BIOS",
        vec![("Maker", dmi("bios_vendor")), ("Version", dmi("bios_version")), ("Date", dmi("bios_date"))],
    ));
    let list = |path: &str| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v
    };
    let mut gpus = Vec::new();
    for dir in list("/sys/bus/pci/devices") {
        if read(dir.join("class")).is_some_and(|c| c.starts_with("0x03")) {
            gpus.push((format!("GPU {}", gpus.len()), crate::drivers::linux::pci_name(&dir)));
        }
    }
    if !gpus.is_empty() {
        out.push(Section { title: "Graphics".into(), rows: gpus });
    }
    let mut drives = Vec::new();
    for dir in list("/sys/block") {
        let size = read_num(dir.join("size")).unwrap_or(0.0) * 512.0;
        if !dir.join("device").exists() || size == 0.0 {
            continue;
        }
        let kind = if read(dir.join("queue/rotational")).as_deref() == Some("0") {
            "solid state"
        } else {
            "rotating or removable"
        };
        let model = read(dir.join("device/model")).unwrap_or_else(|| "Drive".into());
        let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        drives.push((name, format!("{model}, {}, {kind}", format_value(Kind::Data, size))));
    }
    if !drives.is_empty() {
        out.push(Section { title: "Drives".into(), rows: drives });
    }
}

#[cfg(windows)]
fn platform(out: &mut Vec<Section>) {
    const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ProgressPreference = 'SilentlyContinue'
$r = [ordered]@{}
$b = Get-CimInstance Win32_BIOS
$r['BIOS'] = @(@('Maker', $b.Manufacturer), @('Version', $b.SMBIOSBIOSVersion), @('Date', $b.ReleaseDate.ToString('yyyy-MM-dd')))
$r['Memory modules'] = @(Get-CimInstance Win32_PhysicalMemory | ForEach-Object { ,@($_.DeviceLocator, "$($_.Capacity / 1GB) GiB $($_.Manufacturer) $($_.PartNumber) at $($_.ConfiguredClockSpeed) MT/s") })
$r['Graphics'] = @(Get-CimInstance Win32_VideoController | ForEach-Object { ,@($_.Name, "driver $($_.DriverVersion)") })
$r['Drives'] = @(Get-CimInstance Win32_DiskDrive | ForEach-Object { ,@($_.Model, "$([math]::Round($_.Size / 1GB)) GiB $($_.InterfaceType)") })
ConvertTo-Json $r -Depth 4 -Compress
"#;
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    let Ok(text) = crate::util::run("powershell.exe", &args, std::time::Duration::from_secs(60)) else { return };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(text.trim_start_matches('\u{feff}')) else { return };
    for (title, rows) in map {
        let cell = |v: &serde_json::Value| v.as_str().map(|s| s.trim().to_string()).unwrap_or_default();
        let rows: Vec<_> = rows.as_array().into_iter().flatten().map(|r| (cell(&r[0]), cell(&r[1]))).collect();
        if !rows.is_empty() {
            out.push(Section { title, rows });
        }
    }
}

#[cfg(target_os = "macos")]
fn platform(out: &mut Vec<Section>) {
    let args = ["-json", "SPDisplaysDataType", "SPNVMeDataType"];
    let Ok(text) = crate::util::run("system_profiler", &args, std::time::Duration::from_secs(60)) else { return };
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let name = |v: &serde_json::Value| v["_name"].as_str().unwrap_or("").to_string();
    let mut add = |title: &str, items: Vec<(String, String)>| {
        if !items.is_empty() {
            out.push(Section { title: title.into(), rows: items });
        }
    };
    let gpus = json["SPDisplaysDataType"].as_array().into_iter().flatten();
    add(
        "Graphics",
        gpus.map(|g| (name(g), g["sppci_cores"].as_str().map(|c| format!("{c} cores")).unwrap_or_default())).collect(),
    );
    let drives = json["SPNVMeDataType"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|c| c["_items"].as_array().into_iter().flatten());
    add("Drives", drives.map(|d| (name(d), d["size"].as_str().unwrap_or("").to_string())).collect());
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn platform(_: &mut Vec<Section>) {}
