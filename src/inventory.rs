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
        let caches = crate::stress::latency::caches().into_iter();
        let caches = caches.map(|(l, s)| format!("L{l} {}", bytes(s as u64))).collect::<Vec<_>>().join(", ");
        out.extend(section(
            "Processor",
            vec![
                ("Model", cpu.map(|c| c.brand().to_string())),
                ("Cores", System::physical_core_count().ok().map(|n| n.to_string())),
                ("Threads", Some(sys.cpus().len().to_string())),
                ("Instruction sets", Some(crate::stress::cpu::instruction_sets().join(", "))),
                ("Data caches", Some(caches)),
                ("Virtual machine", virtual_machine()),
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
    #[cfg(target_os = "linux")]
    out.extend(batteries());
    out
}

#[cfg(target_os = "linux")]
fn batteries() -> Option<Section> {
    use crate::util::{read, read_num};
    let one = |dir: std::path::PathBuf| {
        // A mouse or a phone has a battery too, but is none of the PC.
        if read(dir.join("type"))? != "Battery" || read(dir.join("scope")).is_some_and(|s| s == "Device") {
            return None;
        }
        let name = dir.file_name()?.to_string_lossy().into_owned();
        let model = [read(dir.join("manufacturer")), read(dir.join("model_name"))].into_iter().flatten();
        let holds = read_num(dir.join("energy_full")).map(|v| format!("{:.1} Wh", v / 1e6));
        let holds = holds.or_else(|| read_num(dir.join("charge_full")).map(|v| format!("{:.1} Ah", v / 1e6)));
        let about = [Some(model.collect::<Vec<_>>().join(" ")), holds, read(dir.join("technology"))];
        let about: Vec<_> = about.into_iter().flatten().filter(|t| !t.is_empty()).collect();
        Some((name, about.join(", ")))
    };
    let mut rows: Vec<_> =
        std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().filter_map(|e| one(e.path())).collect();
    rows.sort();
    (!rows.is_empty()).then(|| Section { title: "Batteries".into(), rows })
}

/// Sensors and benchmarks mean little inside a virtual machine.
fn virtual_machine() -> Option<String> {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        // Newer compilers consider this safe.
        #[allow(unused_unsafe)]
        // SAFETY: every x86-64 processor has the CPUID instruction.
        let guest = unsafe { __cpuid(1) }.ecx >> 31 == 1;
        // Windows with Hyper-V features on looks like a guest although it is the host.
        guest.then(|| if cfg!(windows) { "yes, or Hyper-V is on" } else { "yes" }.into())
    }
    #[cfg(not(target_arch = "x86_64"))]
    None
}

/// What a monitor says about itself: name, native mode, size and year.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn edid(d: &[u8]) -> Option<String> {
    if d.len() < 128 || d[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return None;
    }
    let id = u16::from_be_bytes([d[8], d[9]]);
    let maker: String = [10, 5, 0].map(|s| (b'@' + (id >> s & 31) as u8) as char).iter().collect();
    let blocks = || d[54..126].as_chunks::<18>().0.iter();
    let name = blocks().find(|b| b[..4] == [0, 0, 0, 0xFC] || b[..4] == [0, 0, 0, 0xFE]);
    let name = name
        .map(|b| String::from_utf8_lossy(&b[5..]).split('\n').next().unwrap_or("").trim().to_string())
        .filter(|n| !n.is_empty());
    let name = name.unwrap_or_else(|| format!("{:02X}{:02X}", d[11], d[10]));
    let mut out = if name.starts_with(&maker) { name } else { format!("{maker} {name}") };
    if let Some(t) = blocks().find(|b| b[0] != 0 || b[1] != 0) {
        let n = |low: usize, high: u8| u32::from(t[low]) | u32::from(high) << 8;
        let (w, blank_w) = (n(2, t[4] >> 4), n(3, t[4] & 15));
        let (h, blank_h) = (n(5, t[7] >> 4), n(6, t[7] & 15));
        let clock = f64::from(u16::from_le_bytes([t[0], t[1]])) * 10_000.0;
        let hertz = clock / f64::from(((w + blank_w) * (h + blank_h)).max(1));
        out += &format!(", {w} × {h} at {hertz:.0} Hz");
    }
    if d[21] > 0 && d[22] > 0 {
        let inches = f64::from(d[21]).hypot(f64::from(d[22])) / 2.54;
        out += &format!(", {inches:.1}\"");
    }
    if d[17] > 0 {
        out += &format!(", made in {}", 1990 + u32::from(d[17]));
    }
    Some(out)
}

/// Memory modules from the raw SMBIOS table: (slot, description).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn memory_modules(table: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 4 <= table.len() {
        let (kind, length) = (table[at], usize::from(table[at + 1]));
        let Some(body) = table.get(at..at + length).filter(|b| b.len() >= 4) else { break };
        // Strings follow the structure, each ending in a zero, all ending in another.
        let tail = &table[at + length..];
        let Some(end) = tail.windows(2).position(|w| w == [0, 0]) else { break };
        let strings: Vec<_> = tail[..end].split(|b| *b == 0).map(|s| String::from_utf8_lossy(s)).collect();
        let text = |i: usize| {
            let n = usize::from(*body.get(i)?);
            Some(strings.get(n.checked_sub(1)?)?.trim().to_string()).filter(|s| !s.is_empty())
        };
        let word = |i: usize| body.get(i..i + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
        if kind == 17 {
            let slot = text(0x10).unwrap_or_else(|| format!("Slot {}", out.len()));
            let mib = match word(0x0C) {
                0x7FFF => word(0x1C) | word(0x1E) << 16,
                n if n & 0x8000 != 0 => (n & 0x7FFF) / 1024,
                n => n,
            };
            let description = if mib == 0 || mib == 0xFFFF {
                "empty".into()
            } else {
                let generation = match body.get(0x12) {
                    Some(0x18) => "DDR3",
                    Some(0x1A) => "DDR4",
                    Some(0x1E) => "LPDDR4",
                    Some(0x22) => "DDR5",
                    Some(0x23) => "LPDDR5",
                    _ => "",
                };
                let speed = Some(word(0x20)).filter(|s| *s > 0).map(|s| format!("at {s} MT/s"));
                let size = Some(format_value(Kind::Data, f64::from(mib) * 1_048_576.0));
                let parts = [size, Some(generation.into()), text(0x17), text(0x1A), speed];
                parts.into_iter().flatten().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
            };
            out.push((slot, description));
        }
        at += length + end + 2;
    }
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
    let mut add = |title: &str, rows: Vec<(String, String)>| {
        if !rows.is_empty() {
            out.push(Section { title: title.into(), rows });
        }
    };
    add("Drives", drives);
    let base = |p: &std::path::Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();

    let modules = match std::fs::read("/sys/firmware/dmi/tables/DMI") {
        Ok(table) => memory_modules(&table),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            vec![("Details".into(), "Linux shows them to administrators only; run `sudo system-monitor info`".into())]
        }
        Err(_) => Vec::new(),
    };
    add("Memory modules", modules);

    let monitors = list("/sys/class/drm").into_iter().filter_map(|d| {
        let text = edid(&std::fs::read(d.join("edid")).ok()?)?;
        Some((base(&d).split_once('-').map_or(String::new(), |(_, port)| port.to_string()), text))
    });
    add("Monitors", monitors.collect());

    let links = list("/sys/bus/pci/devices").into_iter().filter_map(|d| {
        let get = |f: &str| read(d.join(f));
        let width = |f: &str| get(f)?.parse::<u32>().ok().filter(|w| (1..=32).contains(w));
        let (now, most) = (width("current_link_width")?, width("max_link_width")?);
        let speed = |f: &str| get(f)?.split_whitespace().next()?.parse::<f64>().ok();
        let (rate, best) = (speed("current_link_speed")?, speed("max_link_speed")?);
        if get("class")?.starts_with("0x0604") {
            return None; // Bridges only repeat what their devices say.
        }
        let name = crate::drivers::linux::pci_name(&d);
        let text = format!("{name}: {rate} GT/s × {now}");
        let text = if (rate, now) == (best, most) { text } else { format!("{text} (up to {best} GT/s × {most})") };
        Some((base(&d).trim_start_matches("0000:").to_string(), text))
    });
    add("PCI Express links", links.collect());

    let usb = list("/sys/bus/usb/devices").into_iter().filter_map(|d| {
        let port = base(&d);
        if port.contains(':') || port.starts_with("usb") {
            return None; // Interfaces and root hubs.
        }
        let maker = read(d.join("manufacturer")).unwrap_or_default();
        let name = read(d.join("product")).unwrap_or_else(|| "Device".into());
        let speed = read(d.join("speed"))?;
        Some((port, format!("{} at {speed} Mbit/s", format!("{maker} {name}").trim())))
    });
    add("USB devices", usb.collect());

    let network = list("/sys/class/net").into_iter().filter(|d| d.join("device").exists()).map(|d| {
        let state = read(d.join("operstate")).unwrap_or_default();
        let speed = read_num(d.join("speed")).filter(|s| *s > 0.0).map(|s| format!(", {s} Mbit/s"));
        let kind = if d.join("wireless").exists() { "Wi-Fi" } else { "wired" };
        let card = std::fs::canonicalize(d.join("device")).ok().filter(|p| p.join("vendor").exists());
        let card = card.map(|p| format!("{}, ", crate::drivers::linux::pci_name(&p))).unwrap_or_default();
        (base(&d), format!("{card}{kind}, {state}{}", speed.unwrap_or_default()))
    });
    add("Network", network.collect());

    let sound = read("/proc/asound/cards").unwrap_or_default();
    let sound = sound.lines().filter_map(|l| {
        let (number, rest) = l.split_once('[')?;
        Some((format!("Card {}", number.trim()), rest.split_once("- ")?.1.trim().to_string()))
    });
    add("Sound", sound.collect());

    let secure_boot = list("/sys/firmware/efi/efivars").into_iter().find(|p| base(p).starts_with("SecureBoot-"));
    let secure_boot = secure_boot.and_then(|p| std::fs::read(p).ok()?.last().copied());
    let boot = if std::path::Path::new("/sys/firmware/efi").exists() { "UEFI" } else { "BIOS (legacy)" };
    out.extend(section(
        "Security",
        vec![
            ("Start mode", Some(boot.into())),
            ("Secure Boot", secure_boot.map(|v| if v == 1 { "on" } else { "off" }.into())),
            ("TPM", read("/sys/class/tpm/tpm0/tpm_version_major").map(|v| format!("version {v}"))),
        ],
    ));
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
$text = { param($codes) -join ($codes | Where-Object { $_ } | ForEach-Object { [char]$_ }) }
$r['Monitors'] = @(Get-CimInstance -Namespace root\wmi WmiMonitorID -ErrorAction SilentlyContinue | ForEach-Object { ,@("$(& $text $_.ManufacturerName) $(& $text $_.UserFriendlyName)", "made in $($_.YearOfManufacture)") })
$r['Network'] = @(Get-CimInstance Win32_NetworkAdapter -Filter 'PhysicalAdapter=TRUE' | ForEach-Object { ,@("$($_.NetConnectionID)", "$($_.Name), $([math]::Round($_.Speed / 1e6)) Mbit/s") })
$r['Sound'] = @(Get-CimInstance Win32_SoundDevice | ForEach-Object { ,@("$($_.Manufacturer)", $_.Name) })
$r['USB devices'] = @(Get-CimInstance Win32_PnPEntity -Filter "PNPDeviceID LIKE 'USB\\%'" | ForEach-Object { ,@("$($_.PNPClass)", $_.Name) })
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
    let args = ["-json", "SPDisplaysDataType", "SPNVMeDataType", "SPMemoryDataType", "SPAudioDataType"];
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
    // Controllers, slots and sound cards all keep their parts in "_items".
    let parts = |kind: &str| -> Vec<serde_json::Value> {
        let groups = json[kind].as_array().into_iter().flatten();
        groups.flat_map(|c| c["_items"].as_array().cloned().unwrap_or_default()).collect()
    };
    let text = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    add("Drives", parts("SPNVMeDataType").iter().map(|d| (name(d), text(d, "size"))).collect());
    let module = |m: &serde_json::Value| {
        let fields = ["dimm_size", "dimm_type", "dimm_speed", "dimm_manufacturer"].map(|k| text(m, k));
        (name(m), fields.join(" ").trim().to_string())
    };
    add("Memory modules", parts("SPMemoryDataType").iter().map(module).collect());
    let sound = |d: &serde_json::Value| (name(d), text(d, "coreaudio_device_manufacturer"));
    add("Sound", parts("SPAudioDataType").iter().map(sound).collect());
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn platform(_: &mut Vec<Section>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_monitor() {
        let mut d = vec![0u8; 128];
        d[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        d[8..12].copy_from_slice(&[0x10, 0xAC, 0x34, 0x12]); // DEL
        (d[17], d[21], d[22]) = (30, 60, 34);
        // 1920x1080 at 60 Hz: 148.5 MHz, blanking 280 and 45.
        d[54..62].copy_from_slice(&[0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40]);
        d[72..85].copy_from_slice(&[0, 0, 0, 0xFC, 0, b'U', b'2', b'7', b'2', b'0', b'Q', b'\n', b' ']);
        assert_eq!(edid(&d).unwrap(), "DEL U2720Q, 1920 × 1080 at 60 Hz, 27.2\", made in 2020");
        assert_eq!(edid(&d[..100]), None);
    }

    #[test]
    fn reads_memory_modules_and_survives_garbage() {
        let mut m = vec![0u8; 0x28];
        (m[0], m[1], m[0x10], m[0x12], m[0x17], m[0x1A]) = (17, 0x28, 1, 0x1A, 2, 3);
        m[0x0C..0x0E].copy_from_slice(&8192u16.to_le_bytes());
        m[0x20..0x22].copy_from_slice(&2666u16.to_le_bytes());
        m.extend(b"DIMM A\0Samsung\0M471A\0\0");
        let mut empty = vec![0u8; 0x28];
        (empty[0], empty[1]) = (17, 0x28);
        m.extend(empty);
        m.extend([0, 0]);
        let got = memory_modules(&m);
        assert_eq!(got[0], ("DIMM A".into(), "8.0 GiB DDR4 Samsung M471A at 2666 MT/s".into()));
        assert_eq!(got[1].1, "empty");
        assert_eq!(memory_modules(&m[..50]).len(), 0);
        assert_eq!(memory_modules(&[17, 1, 0, 0, 0, 0]).len(), 0);
    }
}
