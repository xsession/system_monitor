//! Everything the system tells about one device of the hardware list. The list leaves serial
//! numbers and network addresses out, because it is made to be shared; here they are shown.

#[cfg(target_os = "linux")]
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;

use crate::drivers::Device;

/// Lists in which each row is a device of its own. In the others all rows describe one thing.
const EACH: [&str; 9] = [
    "Graphics",
    "Drives",
    "Memory modules",
    "Monitors",
    "PCI Express links",
    "USB devices",
    "Network",
    "Sound",
    "Batteries",
];

#[derive(Debug, Clone, Default, Serialize)]
pub struct Group {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

#[derive(Debug, Default, Serialize)]
pub struct Details {
    pub section: String,
    pub name: String,
    /// What to call it, and what to look for in a search.
    pub title: String,
    pub groups: Vec<Group>,
    /// What the driver scan says about it.
    pub driver: Option<Device>,
    /// Its sensors have one of these in their id.
    pub sensors: Vec<String>,
    /// Where its files are, such as /dev/sda.
    pub nodes: Vec<String>,
    /// Folders where a drive is mounted.
    pub mounts: Vec<String>,
    /// What needs attention, in sentences.
    pub worries: Vec<String>,
    /// Its partitions and the counters of its life, for a drive.
    pub drive: Option<crate::disks::drive::Drive>,
}

impl Details {
    pub(crate) fn group(&mut self, title: &str, rows: Vec<(&str, Option<String>)>) {
        let rows = rows.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?.trim().to_string())));
        let rows: Vec<_> = rows.filter(|(_, v)| !v.is_empty()).collect();
        if !rows.is_empty() {
            self.groups.push(Group { title: title.into(), rows });
        }
    }
}

/// `list` is the hardware list, `devices` the driver scan. Only what is in the list can be asked for.
pub fn of(list: &Value, devices: &[Device], section: &str, name: &str) -> Result<Details> {
    let known = list.as_array().into_iter().flatten().find(|s| s["title"] == section);
    let known = known.with_context(|| format!("there is no list called {section}"))?;
    let rows: Vec<(String, String)> = serde_json::from_value(known["rows"].clone())?;
    let mut d = Details { section: section.into(), name: name.into(), ..Details::default() };
    if EACH.contains(&section) {
        let at = rows.iter().position(|(k, _)| k == name);
        let at = at.with_context(|| format!("{name} is not in the list any more; read the hardware again"))?;
        let text = &rows[at].1;
        // On Windows and macOS the name comes first, on Linux the place.
        d.title = if cfg!(target_os = "linux") { text.clone() } else { format!("{name} {text}") };
        d.group("In the list", vec![(name, Some(text.clone()))]);
        read(&mut d, at)?;
    } else {
        ensure!(name.is_empty(), "{section} is one device");
        let value = |key: &str| rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        d.title = value("Model").unwrap_or_else(|| section.into());
        d.groups.push(Group { title: section.into(), rows });
        read(&mut d, 0)?;
    }
    let mine = |x: &&Device| {
        d.nodes.iter().any(|n| x.id == *n || x.id.starts_with(&format!("{n} ")))
            || (!cfg!(target_os = "linux") && x.name == name)
    };
    d.driver = devices.iter().find(mine).cloned();
    d.nodes.retain(|n| n.starts_with("/dev/"));
    Ok(d)
}

#[cfg(target_os = "linux")]
fn read(d: &mut Details, at: usize) -> Result<()> {
    linux::read(d, at)?;
    crate::diagnostics::add(d);
    Ok(())
}

/// Windows keeps a list of properties for each device; show those that say something.
#[cfg(not(target_os = "linux"))]
fn read(d: &mut Details, _: usize) -> Result<()> {
    match d.section.as_str() {
        "Processor" => d.sensors.push("cpu/".into()),
        "Memory" => d.sensors.push("memory/".into()),
        _ => {}
    }
    if cfg!(windows) && EACH.contains(&d.section.as_str()) {
        let text = d.groups[0].rows[0].clone();
        let list = |s: &str| s.encode_utf16().map(|c| c.to_string()).collect::<Vec<_>>().join(",");
        let Ok(out) = crate::util::run(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", &windows_script(&list(&text.0), &list(&text.1))],
            std::time::Duration::from_secs(30),
        ) else {
            return Ok(());
        };
        let rows: Vec<(String, String)> =
            serde_json::from_str(out.trim_start_matches('\u{feff}').trim()).unwrap_or_default();
        d.group("Properties", rows.iter().map(|(k, v)| (k.as_str(), Some(v.clone()))).collect());
    }
    Ok(())
}

/// The names come as numbers of characters, so that nothing in them is taken for a command.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn windows_script(first: &str, second: &str) -> String {
    format!(
        r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ProgressPreference = 'SilentlyContinue'
$names = @((-join [char[]]@({first})), (-join [char[]]@({second})))
$d = Get-PnpDevice -PresentOnly | Where-Object {{ $names -contains $_.FriendlyName }} | Select-Object -First 1
$rows = @()
if ($d) {{
  $rows = @(Get-PnpDeviceProperty -InstanceId $d.InstanceId | Where-Object {{ $_.KeyName -like 'DEVPKEY_*' -and $null -ne $_.Data -and $_.Type -notlike '*Binary*' }} | ForEach-Object {{
    ,@(($_.KeyName -replace '^DEVPKEY_(Device_|PciDevice_|NAME$)?', '' -creplace '([a-z])([A-Z])', '$1 $2'), (@($_.Data) -join ', ')) }})
}}
ConvertTo-Json @($rows) -Depth 3 -Compress
"#
    )
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::drivers::linux::{pci_name, usb_class};
    use crate::model::{Kind, format_value};
    use crate::util::{read as text, read_num};

    fn base(p: &Path) -> String {
        p.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
    fn list(path: impl AsRef<Path>) -> Vec<PathBuf> {
        let mut v: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v
    }
    fn link(path: PathBuf) -> Option<String> {
        fs::read_link(path).ok().map(|p| base(&p))
    }
    fn bytes(v: f64) -> String {
        format_value(Kind::Data, v)
    }
    fn yes(v: Option<String>) -> Option<String> {
        v.map(|v| if v == "0" || v == "N" { "no" } else { "yes" }.into())
    }
    fn hex(v: Option<String>) -> Option<String> {
        v.map(|v| v.trim_start_matches("0x").to_string())
    }

    pub fn read(d: &mut Details, at: usize) -> Result<()> {
        // Names come from the list the system gave, but the device may be gone, or never be a path.
        ensure!(!d.name.contains('/') && d.name != ".." && d.name != ".", "{} is not a device", d.name);
        let name = d.name.clone();
        match d.section.as_str() {
            "Graphics" => {
                let gpus = list("/sys/bus/pci/devices").into_iter();
                let mut gpus = gpus.filter(|p| text(p.join("class")).is_some_and(|c| c.starts_with("0x03")));
                pci(d, &gpus.nth(at).context("this card is not there any more")?);
            }
            "PCI Express links" => {
                let full = Path::new("/sys/bus/pci/devices");
                let dir = [full.join(format!("0000:{name}")), full.join(&name)].into_iter().find(|p| p.exists());
                pci(d, &dir.context("this device is not there any more")?);
            }
            "Drives" => drive(d, &there(Path::new("/sys/block").join(name))?),
            "USB devices" => usb(d, &there(Path::new("/sys/bus/usb/devices").join(name))?),
            "Network" => network(d, &there(Path::new("/sys/class/net").join(name))?),
            "Monitors" => {
                let dirs = list("/sys/class/drm").into_iter();
                let dir = { dirs }.find(|p| base(p).split_once('-').is_some_and(|(_, port)| port == name));
                monitor(d, &dir.context("this monitor is not there any more")?);
            }
            "Sound" => sound(d, name.trim_start_matches("Card ")),
            "Batteries" => battery(d, &there(Path::new("/sys/class/power_supply").join(name))?),
            "Processor" => processor(d),
            "Memory" => memory(d),
            _ => {}
        }
        Ok(())
    }

    fn there(p: PathBuf) -> Result<PathBuf> {
        ensure!(p.exists(), "{} is not there any more", base(&p));
        Ok(p)
    }

    fn module(dir: &Path) -> Vec<(&'static str, Option<String>)> {
        let module = link(dir.join("driver/module"));
        let about = module.as_ref().map(|m| Path::new("/sys/module").join(m));
        vec![
            ("Driver", link(dir.join("driver"))),
            ("Module", module),
            ("Module version", about.as_ref().and_then(|p| text(p.join("version")))),
        ]
    }

    fn power(dir: &Path) -> Vec<(&'static str, Option<String>)> {
        vec![
            ("Power state", text(dir.join("power_state")).filter(|s| s != "unknown")),
            ("Running", text(dir.join("power/runtime_status")).filter(|s| s != "unsupported")),
            (
                "Sleeps when idle",
                text(dir.join("power/control")).map(|c| if c == "auto" { "yes" } else { "no" }.to_string()),
            ),
            (
                "Can wake the PC",
                text(dir.join("power/wakeup")).map(|w| if w == "enabled" { "yes" } else { "no" }.into()),
            ),
        ]
    }

    fn pci(d: &mut Details, dir: &Path) {
        let get = |f: &str| text(dir.join(f));
        let address = base(dir);
        d.title = pci_name(dir);
        d.nodes.push(address.clone());
        d.sensors.push(address.trim_start_matches("0000:").to_string());
        let ids = |a: &str, b: &str| Some(format!("{}:{}", hex(get(a))?, hex(get(b))?));
        d.group(
            "Device",
            vec![
                ("Name", Some(d.title.clone())),
                ("PCI address", Some(address)),
                ("Hardware id", ids("vendor", "device")),
                ("Made by (subsystem)", ids("subsystem_vendor", "subsystem_device")),
                ("Revision", hex(get("revision"))),
                ("Class", hex(get("class"))),
                ("Starts the screen", yes(get("boot_vga"))),
            ],
        );
        d.group("Driver", module(dir));
        let lanes = |s: &str, w: &str| {
            let speed = get(s).filter(|s| s != "Unknown")?;
            let width = get(w).filter(|w| w != "0" && w != "63" && w != "255")?;
            Some(format!("{} × {width}", speed.trim_end_matches(" PCIe")))
        };
        let up = fs::canonicalize(dir)
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .filter(|p| p.join("vendor").exists());
        d.group(
            "Connection",
            vec![
                ("Link now", lanes("current_link_speed", "current_link_width")),
                ("Link at most", lanes("max_link_speed", "max_link_width")),
                ("Behind", up.map(|p| format!("{} ({})", pci_name(&p), base(&p)))),
                ("Interrupt", get("irq").filter(|i| i != "0")),
                ("NUMA node", get("numa_node").filter(|n| n != "-1")),
                ("IOMMU group", link(dir.join("iommu_group"))),
            ],
        );
        d.group("Power", power(dir));
        // Each line is start, end and flags of one region.
        let regions = get("resource").unwrap_or_default();
        let number = |s: Option<&str>| u64::from_str_radix(s?.trim_start_matches("0x"), 16).ok();
        let mut rows = Vec::new();
        for (i, l) in regions.lines().take(6).enumerate() {
            let mut f = l.split_whitespace();
            let (Some(from), Some(to), Some(flags)) = (number(f.next()), number(f.next()), number(f.next())) else {
                continue;
            };
            if to > from {
                let kind = if flags & 0x100 != 0 { "ports" } else { "memory" };
                rows.push((
                    format!("Region {i}"),
                    Some(format!("{} of {kind} at {from:#x}", bytes((to - from + 1) as f64))),
                ));
            }
        }
        d.group("Address space", rows.iter().map(|(k, v)| (k.as_str(), v.clone())).collect());
        let children = ["net", "drm", "sound", "nvme", "hwmon", "infiniband"].iter();
        let children = children.map(|k| (*k, list(dir.join(k)).iter().map(|p| base(p)).collect::<Vec<_>>().join(", ")));
        let names = |k| match k {
            "net" => "Network",
            "drm" => "Screens",
            "sound" => "Sound",
            "nvme" => "Drive",
            "hwmon" => "Sensors",
            _ => "InfiniBand",
        };
        d.group("Appears as", children.map(|(k, v)| (names(k), Some(v))).collect());
    }

    fn usb(d: &mut Details, dir: &Path) {
        let get = |f: &str| text(dir.join(f));
        let name = [get("manufacturer"), get("product")].into_iter().flatten().collect::<Vec<_>>().join(" ");
        if !name.is_empty() {
            d.title = name;
        }
        let id = Some(format!("{}:{}", get("idVendor").unwrap_or_default(), get("idProduct").unwrap_or_default()));
        d.nodes.push(format!("usb {}", base(dir)));
        d.group(
            "Device",
            vec![
                ("Maker", get("manufacturer")),
                ("Product", get("product")),
                ("Hardware id", id),
                ("Version", get("bcdDevice")),
                ("Serial number", get("serial")),
                ("Ports", get("maxchild").filter(|n| n != "0")),
            ],
        );
        let up = fs::canonicalize(dir).ok().and_then(|p| p.parent().map(PathBuf::from));
        let up = up.filter(|p| p.join("idVendor").exists()).map(|p| {
            let hub = text(p.join("product")).unwrap_or_else(|| "hub".into());
            format!("{hub} ({})", base(&p))
        });
        let fixed = get("removable").and_then(|r| match r.as_str() {
            "fixed" => Some("no, built in".to_string()),
            "removable" => Some("yes".into()),
            _ => None,
        });
        d.group(
            "Connection",
            vec![
                ("Speed", get("speed").map(|s| format!("{s} Mbit/s"))),
                ("USB version", get("version")),
                ("Behind", up),
                ("Bus and number", get("busnum").zip(get("devnum")).map(|(b, n)| format!("{b}, {n}"))),
                ("Can be unplugged", fixed),
                ("May draw", get("bMaxPower").filter(|p| p != "0mA")),
            ],
        );
        d.group("Power", power(dir));
        let mut rows = Vec::new();
        for i in list(dir).iter().filter(|p| p.join("bInterfaceNumber").exists()) {
            let class = text(i.join("bInterfaceClass")).and_then(|c| u32::from_str_radix(&c, 16).ok()).unwrap_or(0);
            let driver = link(i.join("driver")).unwrap_or_else(|| "no driver".into());
            let own = text(i.join("interface")).map(|n| format!("{n}, ")).unwrap_or_default();
            let number = text(i.join("bInterfaceNumber")).unwrap_or_default();
            rows.push((format!("Function {number}"), Some(format!("{own}{}, {driver}", usb_class(class)))));
            nodes(i, &mut d.nodes, 0);
        }
        d.group("Functions", rows.iter().map(|(k, v)| (k.as_str(), v.clone())).collect());
        let files: Vec<_> = d.nodes.iter().filter(|n| n.starts_with("/dev/")).cloned().collect();
        for f in &files {
            d.sensors.push(format!("io/{}", f.trim_start_matches("/dev/")));
        }
        d.group("Appears as", vec![("Files", Some(files.join(", ")))]);
    }

    /// The files in /dev that belong to a function of a device.
    fn nodes(dir: &Path, out: &mut Vec<String>, depth: u32) {
        for p in list(dir) {
            if depth > 8 || p.is_symlink() || !p.is_dir() {
                continue;
            }
            // Another USB device below a hub has its own entry.
            if p.join("idVendor").exists() {
                continue;
            }
            if let Some(name) = text(p.join("uevent"))
                .and_then(|u| u.lines().find_map(|l| l.strip_prefix("DEVNAME=").map(String::from)))
            {
                out.push(format!("/dev/{name}"));
            }
            nodes(&p, out, depth + 1);
        }
    }

    fn drive(d: &mut Details, dir: &Path) {
        let name = base(dir);
        let get = |f: &str| text(dir.join(f));
        let size = |f: &str| get(f)?.parse::<f64>().ok().filter(|v| *v > 0.0);
        d.title = [get("device/vendor").filter(|v| v != "ATA"), get("device/model")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        d.sensors.extend([format!("io/{name}"), format!("(/dev/{name})")]);
        d.nodes.push(format!("/dev/{name}"));
        let real = fs::canonicalize(dir).unwrap_or_default();
        let path = real.to_string_lossy();
        let way =
            [("/nvme", "NVMe"), ("/usb", "USB"), ("/ata", "SATA"), ("/mmc", "memory card"), ("/virtio", "virtual")];
        let way = way.iter().find(|(p, _)| path.contains(p)).map(|(_, n)| n.to_string());
        let turning =
            get("queue/rotational").map(|r| if r == "0" { "solid state" } else { "rotating or removable" }.into());
        d.group(
            "Device",
            vec![
                ("Model", get("device/model")),
                ("Maker", get("device/vendor").filter(|v| v != "ATA")),
                ("Firmware", get("device/firmware_rev").or_else(|| get("device/rev"))),
                ("Serial number", get("device/serial")),
                ("Size", size("size").map(|s| format!("{} ({:.0} bytes)", bytes(s * 512.0), s * 512.0))),
                ("Kind", turning),
                ("Connected by", way),
                ("Can be taken out", yes(get("removable"))),
                ("Write-protected", yes(get("ro")).filter(|r| r == "yes")),
            ],
        );
        d.group(
            "How it is driven",
            vec![
                (
                    "Sectors",
                    get("queue/logical_block_size")
                        .zip(get("queue/physical_block_size"))
                        .map(|(l, p)| if l == p { format!("{l} bytes") } else { format!("{l} bytes, {p} inside") }),
                ),
                (
                    "Order of requests",
                    get("queue/scheduler")
                        .and_then(|s| Some(s.split_once('[')?.1.split_once(']')?.0.to_string()))
                        .filter(|s| s != "none"),
                ),
                ("Requests at once", get("queue/nr_requests")),
                ("Reads ahead", size("queue/read_ahead_kb").map(|k| bytes(k * 1024.0))),
                ("Write cache", get("queue/write_cache")),
                ("Can free deleted blocks (TRIM)", yes(get("queue/discard_max_bytes"))),
            ],
        );
        // The partitions themselves come from disks::drive.
        let mounted = fs::read_to_string("/proc/mounts").unwrap_or_default();
        let names = list(dir).into_iter().filter(|p| p.join("partition").exists()).chain([dir.to_path_buf()]);
        for part in names.map(|p| format!("/dev/{}", base(&p))) {
            let line = mounted.lines().find(|l| l.split(' ').next() == Some(&part));
            if let Some(folder) = line.and_then(|l| l.split(' ').nth(1)).map(|f| f.replace("\\040", " ")) {
                d.sensors.push(format!("disk{folder}"));
                d.mounts.push(folder);
            }
        }
        // The drive hangs on a USB device, which has the driver.
        let up = real.ancestors().find(|p| p.join("idVendor").exists());
        d.nodes.extend(up.map(|p| format!("usb {}", base(p))));
    }

    fn network(d: &mut Details, dir: &Path) {
        let name = base(dir);
        let get = |f: &str| text(dir.join(f));
        d.sensors.push(format!("net/{name}"));
        let device = fs::canonicalize(dir.join("device")).unwrap_or_default();
        let plugged = device.ancestors().find(|p| p.join("idVendor").exists());
        if device.join("vendor").exists() {
            (d.title, _) = (pci_name(&device), d.nodes.push(base(&device)));
        } else if let Some(p) = plugged {
            d.nodes.push(format!("usb {}", base(p)));
            d.title = text(p.join("product")).unwrap_or_else(|| name.clone());
        }
        let networks = sysinfo::Networks::new_with_refreshed_list().ok();
        let ips = networks.as_ref().and_then(|n| n.iter().find(|(n, _)| n.to_string_lossy() == name.as_str())).map(
            |(_, n)| n.ip_networks().iter().map(|i| format!("{}/{}", i.addr, i.prefix)).collect::<Vec<_>>().join(", "),
        );
        d.group(
            "Connection",
            vec![
                ("State", get("operstate")),
                ("Speed", get("speed").filter(|s| !s.starts_with('-')).map(|s| format!("{s} Mbit/s"))),
                (
                    "Both ways at once",
                    get("duplex").filter(|x| x != "unknown").map(|x| if x == "full" { "yes" } else { "no" }.into()),
                ),
                ("Addresses", ips),
                ("Hardware address", get("address")),
                ("Largest packet", get("mtu").map(|m| format!("{m} bytes"))),
                ("Times it lost or found the link", get("carrier_changes")),
            ],
        );
        let sum = |f: &str| read_num(dir.join("statistics").join(f));
        let count = |f: &str| sum(f).map(|n| format!("{n:.0}"));
        d.group(
            "Since the start",
            vec![
                ("Received", sum("rx_bytes").map(bytes)),
                ("Sent", sum("tx_bytes").map(bytes)),
                (
                    "Errors",
                    count("rx_errors").zip(count("tx_errors")).map(|(r, t)| format!("{r} receiving, {t} sending")),
                ),
                (
                    "Dropped",
                    count("rx_dropped").zip(count("tx_dropped")).map(|(r, t)| format!("{r} receiving, {t} sending")),
                ),
            ],
        );
        d.group("Driver", module(&dir.join("device")));
        d.group("Power", power(&dir.join("device")));
    }

    fn monitor(d: &mut Details, dir: &Path) {
        let get = |f: &str| text(dir.join(f));
        let modes = fs::read_to_string(dir.join("modes")).unwrap_or_default();
        let mut seen: Vec<&str> = Vec::new();
        for m in modes.lines() {
            if !seen.contains(&m) {
                seen.push(m);
            }
        }
        let edid = fs::read(dir.join("edid")).unwrap_or_default();
        let id = |a: usize, b: usize| Some(format!("{:02X}{:02X}", edid.get(a)?, edid.get(b)?));
        let made = edid.get(16).zip(edid.get(17)).filter(|(w, _)| (1..=53).contains(*w));
        let card = fs::canonicalize(dir.join("device/device")).ok().filter(|p| p.join("vendor").exists());
        d.group(
            "Monitor",
            vec![
                ("Port", Some(base(dir))),
                ("On card", card.map(|p| pci_name(&p))),
                ("Status", get("status")),
                ("In use", get("enabled").map(|e| if e == "enabled" { "yes" } else { "no" }.into())),
                ("Power", get("dpms")),
                ("Product code", id(11, 10)),
                ("Made in", made.map(|(w, y)| format!("week {w} of {}", 1990 + u32::from(*y)))),
                ("Input", edid.get(20).map(|b| if b & 0x80 != 0 { "digital" } else { "analog" }.into())),
                ("EDID version", edid.get(18).zip(edid.get(19)).map(|(a, b)| format!("{a}.{b}"))),
                ("Resolutions", Some(seen.join(", "))),
            ],
        );
    }

    fn sound(d: &mut Details, number: &str) {
        if number.parse::<u8>().is_err() {
            return;
        }
        let dir = Path::new("/proc/asound").join(format!("card{number}"));
        let device = fs::canonicalize(format!("/sys/class/sound/card{number}/device")).unwrap_or_default();
        if device.join("vendor").exists() {
            (d.title, _) = (pci_name(&device), d.nodes.push(base(&device)));
        } else if let Some(p) = device.ancestors().find(|p| p.join("idVendor").exists()) {
            d.nodes.push(format!("usb {}", base(p)));
        }
        let mut chips = Vec::new();
        let (mut plays, mut records) = (Vec::new(), Vec::new());
        for p in list(&dir) {
            let name = base(&p);
            if name.starts_with("codec#") {
                let about = fs::read_to_string(&p).unwrap_or_default();
                chips.extend(about.lines().find_map(|l| l.strip_prefix("Codec: ")).map(String::from));
            } else if name.starts_with("pcm") {
                let about = fs::read_to_string(p.join("info")).unwrap_or_default();
                let what =
                    about.lines().find_map(|l| l.strip_prefix("name: ")).filter(|n| !n.is_empty()).unwrap_or(&name);
                if name.ends_with('c') { &mut records } else { &mut plays }.push(what.to_string());
            }
        }
        d.group(
            "Sound card",
            vec![
                ("Short name", text(dir.join("id"))),
                ("Chips", Some(chips.join(", "))),
                ("Outputs", Some(plays.join(", "))),
                ("Inputs", Some(records.join(", "))),
            ],
        );
        d.group("Driver", module(&device));
        d.group("Power", power(&device));
    }

    fn battery(d: &mut Details, dir: &Path) {
        let get = |f: &str| text(dir.join(f));
        let unit = if dir.join("energy_full").exists() { ("energy", "Wh") } else { ("charge", "Ah") };
        let size =
            |f: &str| read_num(dir.join(format!("{}_{f}", unit.0))).map(|v| format!("{:.1} {}", v / 1e6, unit.1));
        let volts = |f: &str| read_num(dir.join(f)).map(|v| format!("{:.2} V", v / 1e6));
        d.sensors.push("battery/".into());
        d.group(
            "Battery",
            vec![
                ("Maker", get("manufacturer")),
                ("Model", get("model_name")),
                ("Technology", get("technology")),
                ("State", get("status")),
                ("Charge", get("capacity").map(|c| format!("{c} %"))),
                ("Holds when full", size("full")),
                ("Held when new", size("full_design")),
                ("Voltage now", volts("voltage_now")),
                ("Voltage by design", volts("voltage_min_design")),
                ("Stops charging at", get("charge_control_end_threshold").map(|c| format!("{c} %"))),
            ],
        );
    }

    fn processor(d: &mut Details) {
        d.sensors.push("cpu/".into());
        let about = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let get = |key: &str| {
            let mut fields = about.lines().filter_map(|l| l.split_once(':'));
            fields.find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string())
        };
        let own = Path::new("/sys/devices/system/cpu/cpu0/cpufreq");
        let clock = |f: &str| read_num(own.join(f)).map(|k| format!("{:.2} GHz", k / 1e6));
        d.group(
            "Chip",
            vec![
                ("Maker", get("vendor_id")),
                (
                    "Family, model, stepping",
                    get("cpu family")
                        .zip(get("model"))
                        .zip(get("stepping"))
                        .map(|((f, m), s)| format!("{f}, {m}, {s}")),
                ),
                ("Microcode", get("microcode")),
                ("Address sizes", get("address sizes")),
            ],
        );
        d.group(
            "Clock",
            vec![
                ("Lowest", clock("cpuinfo_min_freq")),
                ("Highest", clock("cpuinfo_max_freq")),
                (
                    "Allowed now",
                    clock("scaling_min_freq").zip(clock("scaling_max_freq")).map(|(a, b)| format!("{a} to {b}")),
                ),
                ("Chosen by", text(own.join("scaling_driver"))),
                ("Governor", text(own.join("scaling_governor"))),
                ("Preference", text(own.join("energy_performance_preference"))),
            ],
        );
        let holes: Vec<_> = list("/sys/devices/system/cpu/vulnerabilities")
            .iter()
            .filter_map(|p| Some((base(p).replace('_', " "), Some(text(p)?).filter(|t| t != "Not affected"))))
            .collect();
        d.group("Known weaknesses", holes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect());
    }

    fn memory(d: &mut Details) {
        d.sensors.push("memory/".into());
        let about = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let get = |key: &str| {
            let line = about.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
            Some(bytes(line.split_whitespace().next()?.parse::<f64>().ok()? * 1024.0))
        };
        d.group(
            "Now",
            vec![
                ("Available", get("MemAvailable")),
                ("Unused", get("MemFree")),
                ("File cache", get("Cached")),
                ("Shared", get("Shmem")),
                ("Used by the kernel", get("Slab")),
                ("Waiting to be written", get("Dirty")),
                ("Locked", get("Mlocked")),
                ("Swap unused", get("SwapFree")),
                ("Promised to programs", get("Committed_AS")),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_is_in_the_list_can_be_asked_for() {
        let list = json!([{ "title": "Processor", "rows": [["Model", "Fast One"], ["Cores", "6"]] },
            { "title": "Drives", "rows": [["../net", "x"], ["none", "y"]] }]);
        let cpu = of(&list, &[], "Processor", "").unwrap();
        assert_eq!((cpu.title.as_str(), cpu.groups[0].rows.len()), ("Fast One", 2));
        assert!(cpu.sensors.contains(&"cpu/".to_string()));
        let wrong = |section, name| of(&list, &[], section, name).unwrap_err().to_string();
        assert!(wrong("Processor", "x").contains("one device"));
        assert!(wrong("Drives", "sda").contains("not in the list"));
        assert!(wrong("Nothing", "").contains("no list"));
        #[cfg(target_os = "linux")]
        {
            assert!(wrong("Drives", "../net").contains("not a device"));
            assert!(wrong("Drives", "none").contains("not there any more"));
        }
    }

    /// Every entry of the list of this PC has details, whatever is built into it.
    #[test]
    fn every_device_here_can_be_shown() {
        let list = json!(crate::inventory::collect());
        for s in list.as_array().unwrap() {
            let title = s["title"].as_str().unwrap();
            if !EACH.contains(&title) {
                assert!(!of(&list, &[], title, "").unwrap().groups.is_empty());
            } else if cfg!(target_os = "linux") {
                for r in s["rows"].as_array().unwrap() {
                    // A device can be unplugged between the two.
                    if let Ok(d) = of(&list, &[], title, r[0].as_str().unwrap()) {
                        assert!(!d.title.is_empty() && !d.groups.is_empty(), "{title} {r}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_name_cannot_become_a_command() {
        let script = windows_script("39,59", "65");
        assert!(script.contains("@(39,59)") && script.contains("Where-Object { $names"));
    }
}
