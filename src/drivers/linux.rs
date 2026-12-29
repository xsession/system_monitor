//! Linux: PCI and USB devices from sysfs, matched against kernel modules, the
//! kernel log, DKMS and the package manager.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::{Device, Finding, Fix, Report, Status};
use crate::util::{read, read_num, run};

const LIMIT: Duration = Duration::from_secs(15);

/// Names from the pci.ids / usb.ids database most distributions install.
#[derive(Default)]
struct Ids {
    vendors: HashMap<u32, String>,
    products: HashMap<(u32, u32), String>,
}

impl Ids {
    fn load(file: &str) -> Self {
        let folders = ["/usr/share/misc", "/usr/share/hwdata", "/var/lib/usbutils"];
        let text = folders.iter().find_map(|d| fs::read(Path::new(d).join(file)).ok());
        Self::parse(&String::from_utf8_lossy(&text.unwrap_or_default()))
    }

    fn parse(text: &str) -> Self {
        let mut ids = Self::default();
        let mut vendor = None;
        for line in text.lines() {
            if line.starts_with('#') || line.is_empty() || line.starts_with("\t\t") {
                continue;
            }
            let entry = |s: &str| {
                let (id, name) = s.split_once("  ")?;
                Some((u32::from_str_radix(id, 16).ok()?, name.trim().to_string()))
            };
            if let Some(product) = line.strip_prefix('\t') {
                if let (Some(v), Some((p, name))) = (vendor, entry(product)) {
                    ids.products.insert((v, p), name);
                }
            } else if let Some((v, name)) = entry(line).filter(|_| line.as_bytes().get(4) == Some(&b' ')) {
                ids.vendors.insert(v, name);
                vendor = Some(v);
            } else {
                vendor = None; // The device class section follows the vendors.
            }
        }
        ids
    }

    fn name(&self, vendor: u32, product: u32) -> Option<String> {
        let v = self.vendors.get(&vendor)?;
        Some(match self.products.get(&(vendor, product)) {
            Some(p) => format!("{v} {p}"),
            None => format!("{v} device {product:04x}"),
        })
    }
}

static PCI: LazyLock<Ids> = LazyLock::new(|| Ids::load("pci.ids"));
static USB: LazyLock<Ids> = LazyLock::new(|| Ids::load("usb.ids"));

fn hex(path: PathBuf) -> u32 {
    read(path).and_then(|t| u32::from_str_radix(t.trim_start_matches("0x"), 16).ok()).unwrap_or(0)
}

/// Name of a PCI device by its sysfs directory.
pub fn pci_name(dir: &Path) -> String {
    let (vendor, device) = (hex(dir.join("vendor")), hex(dir.join("device")));
    PCI.name(vendor, device).unwrap_or_else(|| format!("PCI device {vendor:04x}:{device:04x}"))
}

/// Class name, and whether such a device normally works without a driver.
fn pci_class(class: u32) -> (&'static str, bool) {
    match class >> 8 {
        0x0600 | 0x0601 | 0x0680 => ("Chipset", true),
        0x0604 => ("PCI bridge", true),
        c => match c >> 8 {
            0x01 => ("Storage", false),
            0x02 => ("Network", false),
            0x03 => ("Graphics", false),
            0x04 => ("Audio & video", false),
            0x05 => ("Chipset memory", true),
            0x07 => ("Communication", false),
            0x08 => ("System peripheral", true),
            0x09 => ("Input", false),
            0x0c => ("Bus controller", false),
            0x0d => ("Wireless", false),
            0x10 => ("Encryption", false),
            0x11 => ("Signal processing", true),
            0x12 => ("Accelerator", false),
            _ => ("Other", true),
        },
    }
}

pub fn usb_class(class: u32) -> &'static str {
    match class {
        0x01 => "Audio",
        0x02 | 0x0a => "Serial port",
        0x03 => "Input",
        0x06 => "Camera or phone",
        0x07 => "Printer",
        0x08 => "Storage",
        0x09 => "USB hub",
        0x0b => "Smart card",
        0x0e => "Video",
        0xe0 => "Wireless",
        _ => "Vendor-specific",
    }
}

fn link_name(path: PathBuf) -> Option<String> {
    Some(fs::read_link(path).ok()?.file_name()?.to_string_lossy().into_owned())
}

fn kernel() -> String {
    read("/proc/sys/kernel/osrelease").unwrap_or_default()
}

/// Version and origin of a loaded module.
fn module_info(module: Option<&str>, kernel: &str) -> (String, String) {
    let dir = module.map(|m| Path::new("/sys/module").join(m));
    let version = dir.as_ref().and_then(|d| read(d.join("version")));
    // Taint flag O marks a module built outside the kernel tree.
    let external = dir.as_ref().and_then(|d| read(d.join("taint"))).is_some_and(|t| t.contains('O'));
    let version = match version {
        Some(v) if external => v,
        Some(v) => format!("{v} (kernel {kernel})"),
        None => format!("kernel {kernel}"),
    };
    (version, if external { "Added separately" } else { "Linux kernel" }.into())
}

fn sorted(path: &str) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Modules the kernel would load for this device.
fn candidates(modalias: Option<String>) -> Vec<String> {
    let Some(alias) = modalias else { return Vec::new() };
    let text = run("modprobe", &["-R", &alias], LIMIT).unwrap_or_default();
    text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn no_driver(device: &mut Device, modalias: Option<String>) {
    let modules = candidates(modalias);
    if let Some(first) = modules.first() {
        device.report(
            Status::Failed,
            format!("The kernel has a driver ({}) but it is not in use.", modules.join(", ")),
            [
                Fix::command("Load the driver.", format!("sudo modprobe {first}")),
                Fix::command("If it does not attach, see why.", format!("sudo dmesg | grep -i {first}")),
                Fix::command(
                    "Check that it is not blocked.",
                    format!("grep -rn {first} /etc/modprobe.d /lib/modprobe.d"),
                ),
            ],
        );
    } else {
        device.report(
            Status::Missing,
            "No driver for this device in the running kernel.",
            [
                Fix::text("Install a newer kernel, or the driver from the device maker."),
                Fix::command("On Ubuntu, list the drivers it can install.", "ubuntu-drivers devices"),
            ],
        );
    }
}

fn pci(kernel: &str) -> Vec<Device> {
    let mut out = Vec::new();
    for dir in sorted("/sys/bus/pci/devices") {
        let (class, optional) = pci_class(hex(dir.join("class")));
        let mut d = Device::new(file_name(&dir), pci_name(&dir), class);
        d.driver = link_name(dir.join("driver"));
        if d.driver.is_some() {
            let module = link_name(dir.join("driver/module"));
            let (version, provider) = module_info(module.as_deref(), kernel);
            (d.version, d.provider) = (Some(version), Some(provider));
        } else if optional {
            d.driver = Some("none needed".into());
        } else {
            no_driver(&mut d, read(dir.join("modalias")));
        }
        let width = |f: &str| read_num(dir.join(f)).filter(|w| (1.0..=32.0).contains(w));
        if let (Some(now), Some(max)) = (width("current_link_width"), width("max_link_width"))
            && now < max
            && class != "PCI bridge"
        {
            d.report(
                Status::Info,
                format!("Uses {now:.0} of its {max:.0} PCIe lanes. That is normal in a smaller slot, but it slows data transfers."),
                [Fix::text("If the slot is full size, reseat the card and check the slot's lane setting in the BIOS.")],
            );
        }
        out.push(d);
    }
    out
}

fn can_open(node: &str) -> bool {
    fs::OpenOptions::new().read(true).write(true).open(node).is_ok()
}

fn usb(kernel: &str) -> Vec<Device> {
    let all = sorted("/sys/bus/usb/devices");
    let mut out = Vec::new();
    for dir in all.iter().filter(|d| !file_name(d).contains(':') && !file_name(d).starts_with("usb")) {
        let id = file_name(dir);
        let (vendor, product) = (hex(dir.join("idVendor")), hex(dir.join("idProduct")));
        let interfaces: Vec<_> = all.iter().filter(|i| file_name(i).starts_with(&format!("{id}:"))).collect();
        let classes: Vec<u32> = interfaces.iter().map(|i| hex(i.join("bInterfaceClass"))).collect();
        if classes.first() == Some(&9) {
            continue; // Hubs only add noise.
        }
        let own_name = read(dir.join("product")).map(|p| p.lines().next().unwrap_or("").trim().to_string());
        let own_name = own_name.filter(|p| !p.is_empty() && !p.contains(':'));
        let name = match (own_name, read(dir.join("manufacturer"))) {
            (Some(p), Some(m)) if !p.starts_with(&m) && !m.contains('\n') => format!("{m} {p}"),
            (Some(p), _) => p,
            _ => USB.name(vendor, product).unwrap_or_else(|| "USB device".into()),
        };
        let class = classes.iter().find(|c| **c != 0xff).or(classes.first()).map_or("Other", |c| usb_class(*c));
        let mut d = Device::new(format!("usb {id} ({vendor:04x}:{product:04x})"), name, class);

        let mut drivers = Vec::new();
        let mut unclaimed = Vec::new();
        for (i, class) in interfaces.iter().zip(&classes) {
            match link_name(i.join("driver")) {
                Some(driver) => {
                    if drivers.is_empty() {
                        let module = link_name(i.join("driver/module"));
                        let (version, provider) = module_info(module.as_deref(), kernel);
                        (d.version, d.provider) = (Some(version), Some(provider));
                    }
                    if !drivers.contains(&driver) {
                        drivers.push(driver);
                    }
                }
                None => unclaimed.push((i, *class)),
            }
        }
        if !drivers.is_empty() {
            d.driver = Some(drivers.join(", "));
        }
        // Standard classes always have a kernel driver; vendor-specific
        // interfaces are usually driven by the maker's program instead.
        let expected = |c: u32| matches!(c, 0x01 | 0x02 | 0x03 | 0x08 | 0x0e);
        if let Some((i, class)) = unclaimed.iter().find(|(_, c)| expected(*c)) {
            let modules = candidates(read(i.join("modalias")));
            let mut fixes = vec![Fix::text(
                "Unplug the device and plug it back in. A program that took over the device also causes this; close it first.",
            )];
            if let Some(m) = modules.first() {
                fixes.push(Fix::command("Load the driver.", format!("sudo modprobe {m}")));
            }
            d.report(
                Status::Failed,
                format!("Its {} function has no driver attached.", usb_class(*class).to_lowercase()),
                fixes,
            );
        } else if drivers.is_empty() && !unclaimed.is_empty() {
            let bus = read_num(dir.join("busnum")).unwrap_or(0.0);
            let number = read_num(dir.join("devnum")).unwrap_or(0.0);
            let node = format!("/dev/bus/usb/{bus:03}/{number:03}");
            d.driver = Some("none needed (used directly by programs)".into());
            if !can_open(&node) {
                d.report(
                    Status::Warning,
                    "Programs you run cannot open this device: your user has no permission.",
                    [
                        Fix::command(
                            "Give logged-in users access with a udev rule.",
                            format!("echo 'SUBSYSTEM==\"usb\", ATTR{{idVendor}}==\"{vendor:04x}\", ATTR{{idProduct}}==\"{product:04x}\", TAG+=\"uaccess\"' | sudo tee /etc/udev/rules.d/70-usb-{vendor:04x}-{product:04x}.rules"),
                        ),
                        Fix::command("Apply it, then plug the device in again.", "sudo udevadm control --reload"),
                    ],
                );
            }
        }
        out.push(d);
    }
    out
}

struct LogProblem {
    device: Option<String>,
    status: Status,
    text: String,
    fixes: Vec<Fix>,
}

/// Recognise driver failures in one kernel log line.
fn classify(line: &str) -> Option<LogProblem> {
    let line = line.split_once("kernel: ").map_or(line, |(_, l)| l).trim();
    let device = line.split([' ', ',', '(', ')']).find_map(|w| {
        let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        // 0000:01:00.0, or 1-2.3 (with an optional :1.0 interface).
        let pci = w.len() == 12 && w.as_bytes()[4] == b':' && w.as_bytes()[7] == b':' && w.as_bytes()[10] == b'.';
        let port = w.split(':').next().unwrap_or("");
        let usb = port.contains('-')
            && port.starts_with(|c: char| c.is_ascii_digit())
            && port.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '.'));
        if pci { Some(w.to_string()) } else { usb.then(|| port.to_string()) }
    });
    let lower = line.to_lowercase();
    let has = |s: &str| lower.contains(s);
    let (status, text, fixes) = if has("direct firmware load for") && has("failed") {
        let file = line.split_whitespace().skip_while(|w| *w != "for").nth(1).unwrap_or("a file");
        (
            Status::Warning,
            format!("Firmware file {file} could not be loaded."),
            vec![Fix::command(
                "Install or update the firmware package (Debian and Ubuntu).",
                "sudo apt install --reinstall linux-firmware",
            )],
        )
    } else if (has("probe with driver") || has("probe of")) && has("failed with error") {
        (
            Status::Failed,
            format!("The driver failed to start: {line}"),
            vec![Fix::text(
                "Update the kernel and the BIOS. If it began after an update, start the previous kernel from the boot menu.",
            )],
        )
    } else if has("nvrm: xid") {
        (
            Status::Failed,
            format!("The GPU reported an error: {line}"),
            vec![
                Fix::text(
                    "Look the Xid number up in NVIDIA's Xid documentation. Check power cables, temperature and any overclock.",
                ),
                Fix::command("On Ubuntu, reinstall the recommended driver.", "sudo ubuntu-drivers install"),
            ],
        )
    } else if has("api mismatch") && has("nvrm") {
        (
            Status::Failed,
            "The NVIDIA kernel module and libraries have different versions.".into(),
            vec![Fix::command("Restart to load the matching module.", "sudo reboot")],
        )
    } else if has("unable to enumerate usb device") || has("device descriptor read") && has("error") {
        (
            Status::Failed,
            format!("A USB device could not be recognised: {line}"),
            vec![Fix::text("Try another port and cable, and connect it without a hub.")],
        )
    } else if has("firmware update available") {
        (Status::Info, "The driver says a firmware update is available from the maker.".into(), vec![])
    } else {
        return None;
    };
    Some(LogProblem { device, status, text, fixes })
}

/// Kernel messages of this boot, from whichever source we may read.
fn kernel_log(report: &mut Report) -> String {
    let mut text = run("journalctl", &["-k", "-b", "-o", "cat", "--no-pager"], LIMIT).unwrap_or_default();
    // The journal drops old messages; the boot-time copy still has them.
    let boot = read("/var/log/dmesg");
    if text.is_empty() && boot.is_none() {
        text = run("dmesg", &[], LIMIT).unwrap_or_default();
    }
    text.push('\n');
    text.push_str(&boot.unwrap_or_default());
    if text.trim().is_empty() {
        report.notes.push("The kernel log is not readable, so past driver errors are not included. Run as root, or join the adm group.".into());
    }
    text
}

fn apply_log(report: &mut Report, log: &str) {
    let mut seen = HashSet::new();
    for line in log.lines() {
        let Some(mut p) = classify(line) else { continue };
        if !seen.insert((p.device.clone(), p.text.clone())) || seen.len() > 200 {
            continue;
        }
        let owner = p
            .device
            .as_ref()
            .and_then(|id| report.devices.iter_mut().find(|d| d.id == *id || d.id.starts_with(&format!("usb {id} "))));
        match owner {
            Some(d) => {
                // Many drivers try several firmware versions; one that is
                // running got what it needed.
                if p.text.starts_with("Firmware file") && d.driver.is_some() {
                    p.status = Status::Info;
                    p.text.push_str(" The device works, so this file was probably optional.");
                    p.fixes.clear();
                }
                d.report(p.status, p.text, p.fixes);
            }
            None if p.status <= Status::Warning => report.findings.push(Finding {
                title: "Kernel log".into(),
                status: Status::Warning,
                detail: p.text,
                fixes: p.fixes,
            }),
            None => {}
        }
    }
}

/// Modules `dkms status` lists that were not built for this kernel.
fn dkms_missing(text: &str, kernel: &str) -> Vec<String> {
    let mut all: Vec<&str> = Vec::new();
    let mut good = HashSet::new();
    for line in text.lines() {
        let Some((head, state)) = line.rsplit_once(": ") else { continue };
        let Some(module) = head.split(',').next().map(str::trim) else { continue };
        if !all.contains(&module) {
            all.push(module);
        }
        if head.contains(kernel) && state.starts_with("installed") {
            good.insert(module);
        }
    }
    all.into_iter().filter(|m| !good.contains(m)).map(String::from).collect()
}

fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect()
}

fn upgradable(text: &str) -> Vec<String> {
    let wanted = [
        "linux-image",
        "linux-generic",
        "linux-firmware",
        "nvidia-driver",
        "mesa-",
        "intel-microcode",
        "amd64-microcode",
    ];
    text.lines()
        .filter(|l| wanted.iter().any(|w| l.starts_with(w)))
        .filter_map(|l| {
            let name = l.split('/').next()?;
            Some(format!("{name} {}", l.split_whitespace().nth(1)?))
        })
        .collect()
}

fn system_findings(report: &mut Report, kernel: &str) {
    let microcode = read("/sys/devices/system/cpu/vulnerabilities/old_microcode").unwrap_or_default();
    if microcode.starts_with("Vulnerable") {
        report.findings.push(Finding {
            title: "The processor's microcode is out of date".into(),
            status: Status::Warning,
            detail: "The kernel knows a newer version, which fixes security holes or crashes.".into(),
            fixes: vec![Fix::text(
                "Install the package intel-microcode or amd64-microcode (microcode_ctl, intel-ucode or amd-ucode on other systems) and restart, or update the BIOS.",
            )],
        });
    }
    let mut add = |title: &str, status, detail: String, fixes| {
        report.findings.push(Finding { title: title.into(), status, detail, fixes });
    };
    if let Some(loaded) = read("/sys/module/nvidia/version") {
        let installed = run("modinfo", &["-F", "version", "nvidia"], LIMIT).unwrap_or_default();
        let installed = installed.trim();
        if !installed.is_empty() && installed != loaded {
            add(
                "NVIDIA driver was updated but not loaded",
                Status::Failed,
                format!(
                    "Version {loaded} is running and {installed} is installed. GPU programs fail until they match."
                ),
                vec![Fix::command("Restart the PC.", "sudo reboot")],
            );
        }
    }
    let missing = dkms_missing(&run("dkms", &["status"], LIMIT).unwrap_or_default(), kernel);
    if !missing.is_empty() {
        add(
            "Extra driver modules not built for this kernel",
            Status::Failed,
            format!("Not available in kernel {kernel}: {}.", missing.join(", ")),
            vec![
                Fix::command(
                    "Install the headers the build needs.",
                    format!("sudo apt install linux-headers-{kernel}"),
                ),
                Fix::command("Build and install the modules.", "sudo dkms autoinstall"),
            ],
        );
    }
    let newest = sorted("/lib/modules")
        .into_iter()
        .filter(|d| d.join("modules.dep").exists())
        .map(|d| file_name(&d))
        .max_by_key(|v| version_key(v));
    let newer = newest.filter(|n| version_key(n) > version_key(kernel));
    if let Some(n) = newer {
        add(
            "A newer kernel is installed",
            Status::Warning,
            format!("Kernel {kernel} is running and {n} is waiting for a restart."),
            vec![Fix::command("Restart the PC.", "sudo reboot")],
        );
    } else if Path::new("/var/run/reboot-required").exists() {
        let mut packages: Vec<_> =
            read("/var/run/reboot-required.pkgs").unwrap_or_default().lines().map(String::from).collect();
        packages.sort();
        packages.dedup();
        add(
            "Restart needed",
            Status::Warning,
            format!("Updates are waiting for a restart: {}.", packages.join(", ")),
            vec![Fix::command("Restart the PC.", "sudo reboot")],
        );
    }
    let updates = upgradable(&run("apt", &["list", "--upgradable"], LIMIT).unwrap_or_default());
    if !updates.is_empty() {
        add(
            "Driver updates available",
            Status::Warning,
            format!("Newer versions: {}.", updates.join(", ")),
            vec![Fix::command("Install all updates.", "sudo apt update && sudo apt full-upgrade")],
        );
    }
    // Portable, laptop, notebook, sub-notebook, convertible, detachable.
    let laptop = matches!(read_num("/sys/class/dmi/id/chassis_type").unwrap_or(0.0) as u32, 8 | 9 | 10 | 14 | 31 | 32);
    let inputs = read("/proc/bus/input/devices").unwrap_or_default();
    if laptop && !inputs.is_empty() && !has_touchpad(&inputs) {
        add(
            "No touchpad found",
            Status::Failed,
            "This is a laptop, but Linux sees no touchpad, so no driver could attach to one.".into(),
            vec![
                Fix::text("Look for a touchpad setting in the BIOS, and for a touchpad key on the keyboard."),
                Fix::command("Load the usual touchpad driver by hand.", "sudo modprobe i2c_hid_acpi"),
                Fix::text("Update the BIOS. If the laptop was opened recently, check the touchpad's ribbon cable."),
            ],
        );
    }
}

/// Touchpads are absolute devices with the "pointer" property.
fn has_touchpad(inputs: &str) -> bool {
    inputs.split("\n\n").any(|block| {
        let field = |key: &str| block.lines().find_map(|l| l.strip_prefix(key)).unwrap_or("").trim().to_string();
        let prop = field("B: PROP=").split(' ').next_back().and_then(|p| u64::from_str_radix(p, 16).ok()).unwrap_or(0);
        let pointer = prop & 1 == 1 && !matches!(field("B: ABS=").as_str(), "" | "0");
        let name = field("N: Name=").to_lowercase();
        pointer || name.contains("touchpad") || name.contains("trackpad")
    })
}

pub fn scan() -> Report {
    let kernel = kernel();
    let mut report = Report { system: format!("Linux {kernel}"), ..Default::default() };
    report.devices = pci(&kernel);
    report.devices.extend(usb(&kernel));
    let log = kernel_log(&mut report);
    apply_log(&mut report, &log);
    system_findings(&mut report, &kernel);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_database() {
        let ids = Ids::parse(
            "# c\n10de  NVIDIA\n\t1db6  Tesla V100\n\t\t10de 124a  Sub\n8086  Intel\nC 03  Display\n\t00  VGA\n",
        );
        assert_eq!(ids.name(0x10de, 0x1db6).unwrap(), "NVIDIA Tesla V100");
        assert_eq!(ids.name(0x8086, 1).unwrap(), "Intel device 0001");
        assert_eq!(ids.name(3, 0), None);
    }

    #[test]
    fn kernel_messages() {
        let c = classify("iwlwifi 0000:07:00.0: Direct firmware load for iwl-9.ucode failed with error -2").unwrap();
        assert_eq!(c.device.as_deref(), Some("0000:07:00.0"));
        assert!(c.text.contains("iwl-9.ucode"));
        let c = classify("[ 5.9] kernel: peak_usb 1-2.3:1.0: Firmware update available. Please contact").unwrap();
        assert_eq!((c.device.as_deref(), c.status), (Some("1-2.3"), Status::Info));
        let c = classify("NVRM: Xid (PCI:0000:01:00): 79, GPU has fallen off the bus.").unwrap();
        assert_eq!(c.status, Status::Failed);
        assert!(classify("usb 1-1: new high-speed USB device").is_none());
        assert!(classify("ACPI Error: AE_NOT_FOUND").is_none());
    }

    #[test]
    fn dkms_state() {
        let t = "nvidia/580, 6.8.0-1, x86_64: installed\nnvidia/580, 6.8.0-2, x86_64: installed\nvbox/7, 6.8.0-1, x86_64: installed\nfoo/1: added\n";
        assert_eq!(dkms_missing(t, "6.8.0-2"), ["vbox/7", "foo/1"]);
        assert!(version_key("6.10.0-2") > version_key("6.8.0-155"));
    }

    #[test]
    fn touchpads() {
        assert!(has_touchpad("N: Name=\"ELAN0001 04F3\"\nB: PROP=5\nB: ABS=2e0800000000003"));
        assert!(!has_touchpad("N: Name=\"2.4G Mouse\"\nB: PROP=0\nB: REL=1943\n\nN: Name=\"Video Bus\"\nB: PROP=0"));
    }

    #[test]
    fn package_updates() {
        let t =
            "Listing...\nlinux-image-generic/noble 6.8.0-163.163 amd64 [upgradable from: x]\nvim/noble 9 amd64 [x]\n";
        assert_eq!(upgradable(t), ["linux-image-generic 6.8.0-163.163"]);
    }
}
