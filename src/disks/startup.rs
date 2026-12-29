//! How the PC starts, with one system or several: what is installed, what the firmware and GRUB
//! know about it, what is wrong, and repairs. Facts are collected first and judged without looking
//! at the PC again, so that every judgement can be tested.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::parts::{Progress, State, helped};
use super::stick::{Mounted, root};
use crate::hub::lock;
use crate::util::exec;

const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(1200);
/// GRUB runs the scripts of this folder by their names, and before its own ones for systems.
const ORDER: &str = "/etc/grub.d/06_system-monitor";
const BACKUPS: &str = "/var/backups/system-monitor";
const WINDOWS_LOADER: &str = "efi/microsoft/boot/bootmgfw.efi";

// ---------------------------------------------------------------- facts

/// One partition.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub node: String,
    pub disk: String,
    pub number: u32,
    pub fs: String,
    pub uuid: String,
    pub label: String,
    pub part_uuid: String,
    pub esp: bool,
    pub size: u64,
    pub mounts: Vec<String>,
    /// Its files could be read.
    pub seen: bool,
}

/// An entry of the UEFI firmware.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub part_uuid: Option<String>,
    /// With / and in small letters, without one at the start.
    pub file: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Firmware {
    pub current: Option<String>,
    pub next: Option<String>,
    pub order: Vec<String>,
    pub entries: Vec<Entry>,
}

/// What an EFI system partition holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Esp {
    pub node: String,
    /// Programs, written like in `Entry`.
    pub files: Vec<String>,
    /// Windows' list of what to start is there.
    pub bcd: bool,
    pub free: Option<u64>,
    /// Folder of a GRUB, and the file system that it looks for its menu on.
    pub grubs: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linux {
    pub node: String,
    pub name: String,
    pub running: bool,
    /// The folder of its loader on the EFI system partition.
    pub id: String,
    pub kernels: usize,
    pub menu: Option<Menu>,
    /// `grub-install` and `update-grub` are there, and the files for UEFI and for BIOS.
    pub tools: bool,
    pub uefi: bool,
    pub bios: bool,
    pub prober: bool,
    /// Lines of fstab whose file system is not on this PC: its name, and where it belongs.
    pub lost: Vec<(String, String)>,
    pub efi_mount: bool,
}

/// Something in GRUB's menu that can be moved: an entry, a submenu, or all that one script makes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unit {
    pub id: String,
    pub title: String,
    pub script: String,
}

/// The menu of GRUB.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Menu {
    pub titles: Vec<String>,
    /// What stands at its top level, in order.
    pub units: Vec<Unit>,
    /// What starts by itself, in the words of GRUB: a number, an id or "saved".
    pub default: String,
    /// The order was chosen here.
    pub ordered: bool,
    /// File systems that its entries start from.
    pub starts: Vec<String>,
    pub shown: bool,
    pub seconds: Option<u32>,
    /// The search for other systems is switched off.
    pub alone: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsAt {
    pub node: String,
    pub uefi: bool,
    /// It sleeps, or was shut down with the fast start.
    pub asleep: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    pub uefi: bool,
    pub secure: Option<bool>,
    pub firmware: Option<Firmware>,
    pub places: Vec<Place>,
    pub esps: Vec<Esp>,
    pub linux: Vec<Linux>,
    pub windows: Vec<WindowsAt>,
    /// The clock of the PC holds local time, as Windows wants it.
    pub local_clock: Option<bool>,
    /// Drives with an MBR table: whether there is a program in the first sector, and an active partition.
    pub mbr: Vec<(String, bool, bool)>,
    /// The administrator looked, so nothing was hidden.
    pub complete: bool,
    pub read: u64,
}

impl Facts {
    fn place(&self, node: &str) -> Option<&Place> {
        self.places.iter().find(|p| p.node == node)
    }
    fn by_part(&self, id: &str) -> Option<&Place> {
        self.places.iter().find(|p| !p.part_uuid.is_empty() && p.part_uuid.eq_ignore_ascii_case(id))
    }
    fn esp(&self, node: &str) -> Option<&Esp> {
        self.esps.iter().find(|e| e.node == node)
    }
    fn running(&self) -> Option<&Linux> {
        self.linux.iter().find(|l| l.running)
    }
    /// The EFI partition for a system: on its own drive if there is one.
    fn esp_for(&self, node: &str) -> Option<&Place> {
        let disk = &self.place(node)?.disk;
        let mut all = self.places.iter().filter(|p| p.esp && p.fs == "vfat").collect::<Vec<_>>();
        all.sort_by_key(|p| p.disk != *disk);
        all.first().copied()
    }
}

/// Find a file whatever its letters, as FAT and NTFS do.
fn find(dir: &Path, path: &str) -> Option<PathBuf> {
    let mut at = dir.to_path_buf();
    for part in path.split('/') {
        let direct = at.join(part);
        at = if direct.exists() {
            direct
        } else {
            let same = |e: &fs::DirEntry| e.file_name().to_string_lossy().eq_ignore_ascii_case(part);
            fs::read_dir(&at).ok()?.flatten().find(same)?.path()
        };
    }
    Some(at)
}

fn after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    Some(line.split_once(key)?.1.trim().trim_matches(['"', '\'']))
}

/// What `efibootmgr -v` prints.
fn firmware(text: &str) -> Firmware {
    let mut f = Firmware::default();
    let ids = |s: &str| s.split(',').map(|i| i.trim().to_string()).filter(|i| !i.is_empty()).collect::<Vec<_>>();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("BootCurrent:") {
            f.current = Some(v.trim().into());
        } else if let Some(v) = line.strip_prefix("BootNext:") {
            f.next = Some(v.trim().into());
        } else if let Some(v) = line.strip_prefix("BootOrder:") {
            f.order = ids(v);
        } else if let Some(rest) = line.strip_prefix("Boot") {
            let Some((id, rest)) = rest.split_at_checked(4) else { continue };
            if !id.chars().all(|c| c.is_ascii_hexdigit()) || !rest.starts_with(['*', ' ']) {
                continue;
            }
            let (name, way) = rest[1..].split_once('\t').unwrap_or((&rest[1..], ""));
            // HD(3,GPT,uuid,0x800,0x100000)/File(\EFI\ubuntu\shimx64.efi), or without "File(".
            let part_uuid = way.split_once("GPT,").and_then(|(_, r)| r.split([',', ')']).next()).map(str::to_lowercase);
            let low = way.to_ascii_lowercase();
            let file = low.find(".efi").and_then(|end| {
                let begin = low[..end].find('\\')?;
                Some(low[begin..end + 4].replace('\\', "/").trim_start_matches('/').to_string())
            });
            f.entries.push(Entry {
                id: id.into(),
                name: name.trim().into(),
                active: rest.starts_with('*'),
                part_uuid,
                file,
            });
        }
    }
    f
}

fn esp(dir: &Path, node: &str) -> Esp {
    let mut e = Esp { node: node.into(), ..Esp::default() };
    let Some(efi) = find(dir, "EFI") else { return e };
    let mut open = vec![(efi, "efi".to_string(), 0)];
    while let Some((at, name, deep)) = open.pop() {
        for f in fs::read_dir(at).into_iter().flatten().flatten() {
            let own = format!("{name}/{}", f.file_name().to_string_lossy().to_lowercase());
            if f.path().is_dir() {
                if deep < 3 {
                    open.push((f.path(), own, deep + 1));
                }
            } else if own.ends_with(".efi") {
                e.files.push(own);
            } else if own.ends_with("/grub.cfg") {
                let text = fs::read_to_string(f.path()).unwrap_or_default();
                let search = text.lines().find(|l| l.trim_start().starts_with("search"));
                if let Some(id) = search.and_then(|l| {
                    l.split_whitespace().find(|w| w.len() >= 9 && w.contains('-') && !w.starts_with("--"))
                }) {
                    e.grubs.push((name.clone(), id.into()));
                }
            } else if own == "efi/microsoft/boot/bcd" {
                e.bcd = true;
            }
        }
    }
    e.files.sort();
    e
}

/// The parts of a menu, as `grub-order.sh` takes it apart.
fn units(cfg: &str) -> Vec<Unit> {
    let quoted = |l: &str| {
        let quote = if l.find(['\'', '"']).is_some_and(|i| l[i..].starts_with('"')) { '"' } else { '\'' };
        l.split(quote).nth(1).unwrap_or("").to_string()
    };
    let (mut all, mut script, mut inside) = (Vec::<Unit>::new(), String::new(), false);
    for l in cfg.lines() {
        if let Some(s) = l
            .strip_prefix("### BEGIN /etc/grub.d/")
            .and_then(|r| r.strip_suffix(" ###"))
            .or_else(|| l.strip_prefix("# system-monitor script "))
        {
            script = s.into();
        } else if inside {
            inside = !l.starts_with('}');
        } else if l.starts_with("menuentry ") || l.starts_with("submenu ") {
            inside = true;
            let id = l
                .split_once("menuentry_id_option '")
                .and_then(|(_, r)| r.split('\'').next())
                .map_or_else(|| quoted(l), String::from);
            all.push(Unit { id, title: quoted(l), script: script.clone() });
        } else if l.starts_with([' ', '\t']) && l.trim_start().starts_with("menuentry ") {
            // Inside of a condition, so the script can only move as a whole.
            let id = format!("script:{script}");
            if !all.iter().any(|u| u.script == script) {
                all.push(Unit { id, title: quoted(l), script: script.clone() });
            }
        }
    }
    all
}

fn menu(cfg: &str, defaults: &str) -> Menu {
    let mut m = Menu { units: units(cfg), ordered: cfg.contains(&format!("### BEGIN {ORDER} ###")), ..Menu::default() };
    for l in cfg.lines().map(str::trim) {
        if l.starts_with("menuentry ") || l.starts_with("submenu ") {
            let quote = if l.find(['\'', '"']).is_some_and(|i| l[i..].starts_with('"')) { '"' } else { '\'' };
            m.titles.extend(l.split(quote).nth(1).map(String::from));
        }
        // Only the plain lines: others are for when the last start failed.
        if let Some(v) = l.strip_prefix("set timeout_style=") {
            m.shown = v == "menu";
        }
        if l.starts_with("search") || l.starts_with("linux") {
            let ids = l
                .split_whitespace()
                .map(|w| w.trim_start_matches("root=UUID="))
                .filter(|w| w.len() >= 9 && w.contains('-') && !w.contains(['=', '/']) && !w.starts_with('-'));
            m.starts.extend(ids.map(String::from));
        }
    }
    m.starts.sort();
    m.starts.dedup();
    let set = |key: &str| {
        defaults.lines().rev().find_map(|l| l.trim().strip_prefix(key)).map(|v| v.trim_matches(['"', '\'']).to_string())
    };
    m.alone = set("GRUB_DISABLE_OS_PROBER=").as_deref() == Some("true");
    m.default = set("GRUB_DEFAULT=").unwrap_or_else(|| "0".into());
    m.seconds = set("GRUB_TIMEOUT=").and_then(|v| v.parse().ok());
    // Without the line that hides it, the menu shows.
    m.shown |= !cfg.contains("timeout_style=hidden") && m.seconds != Some(0);
    m
}

/// Lines of fstab that name a file system which none of the partitions has.
fn lost(fstab: &str, places: &[Place]) -> Vec<(String, String)> {
    let gone = |l: &str| {
        let mut w = l.split_whitespace();
        let (what, place, _, options) = (w.next()?, w.next()?, w.next()?, w.next().unwrap_or(""));
        let id = what.split_once('=').filter(|(k, _)| ["UUID", "PARTUUID"].contains(k))?;
        let value = id.1.trim_matches('"');
        let known = places.iter().any(|p| [&p.uuid, &p.part_uuid].iter().any(|u| u.eq_ignore_ascii_case(value)));
        let needed = !options.split(',').any(|o| o == "nofail" || o == "noauto");
        (!known && needed).then(|| (what.to_string(), place.to_string()))
    };
    fstab.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(gone).collect()
}

fn linux(dir: &Path, node: &str, places: &[Place]) -> Option<Linux> {
    let about = fs::read_to_string(dir.join("etc/os-release"))
        .or_else(|_| fs::read_to_string(dir.join("usr/lib/os-release")))
        .ok()?;
    let get =
        |key: &str| about.lines().find(|l| l.starts_with(key)).and_then(|l| after(l, "=")).unwrap_or("").to_string();
    let text = |p: &str| fs::read_to_string(dir.join(p)).unwrap_or_default();
    let has = |p: &str| dir.join(p).exists();
    let (id, like) = (get("ID="), get("ID_LIKE="));
    let fstab = text("etc/fstab");
    let cfg = ["boot/grub/grub.cfg", "boot/grub2/grub.cfg"].iter().map(|p| text(p)).find(|t| !t.is_empty());
    let kernels = fs::read_dir(dir.join("boot"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().starts_with("vmlinuz-"))
        .count();
    Some(Linux {
        node: node.into(),
        name: get("PRETTY_NAME="),
        running: false,
        // The signed loader of Ubuntu only looks in this folder, also in systems made from Ubuntu.
        id: if like.split(' ').any(|w| w == "ubuntu") { "ubuntu".into() } else { id },
        kernels,
        menu: cfg.map(|c| menu(&c, &text("etc/default/grub"))),
        tools: has("usr/sbin/grub-install") && has("usr/sbin/update-grub"),
        uefi: has("usr/lib/grub/x86_64-efi"),
        bios: has("usr/lib/grub/i386-pc"),
        prober: has("usr/bin/os-prober") || has("usr/sbin/os-prober"),
        lost: lost(&fstab, places),
        efi_mount: fstab.lines().any(|l| {
            !l.trim_start().starts_with('#')
                && l.split_whitespace()
                    .nth(1)
                    .is_some_and(|m| ["/boot/efi", "/efi", "/boot"].contains(&m) && l.contains("vfat"))
        }),
    })
}

fn windows(dir: &Path, node: &str) -> Option<WindowsAt> {
    let system = find(dir, "Windows/System32")?;
    find(&system, "ntoskrnl.exe").or_else(|| find(&system, "winload.efi"))?;
    let sleep = find(dir, "hiberfil.sys").and_then(|p| {
        let mut head = [0; 4];
        std::io::Read::read_exact(&mut fs::File::open(p).ok()?, &mut head).ok()?;
        Some(head.eq_ignore_ascii_case(b"hibr"))
    });
    Some(WindowsAt { node: node.into(), uefi: find(&system, "winload.efi").is_some(), asleep: sleep.unwrap_or(false) })
}

/// The drive list tells FAT12, FAT16 and FAT32 apart; for mounting all are one.
fn kernel_name(fs: &str) -> String {
    if fs.starts_with("FAT") { "vfat".into() } else { fs.into() }
}

/// Everything that can be known. Only the administrator may look into partitions that are not mounted.
pub fn facts() -> Result<Facts> {
    ensure!(cfg!(target_os = "linux"), "how the PC starts is only read on Linux");
    let me = root();
    let mut f = Facts {
        uefi: Path::new("/sys/firmware/efi").exists(),
        complete: me,
        read: crate::util::now_ms(),
        ..Facts::default()
    };
    for d in super::drive::layouts()? {
        for p in d.parts.iter().filter(|p| p.inside.is_none()) {
            let node = format!("/dev/{}", p.name);
            let digits = node.len() - node.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            let number = if node == d.path { 0 } else { node[node.len() - digits..].parse().unwrap_or(0) };
            let clean = |o: &Option<String>| o.clone().unwrap_or_default();
            let kind = clean(&p.kind);
            f.places.push(Place {
                node,
                disk: d.path.clone(),
                number,
                fs: kernel_name(&clean(&p.fs)),
                uuid: clean(&p.uuid),
                label: clean(&p.label),
                part_uuid: clean(&p.id),
                esp: kind.contains("EFI"),
                size: p.size,
                mounts: p.mounts.clone(),
                seen: false,
            });
        }
        if me && d.table.as_deref() == Some("MBR") {
            let mut first = [0; 512];
            if fs::File::open(&d.path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut first)).is_ok() {
                let active = (0..4).any(|n| first[446 + n * 16] == 0x80);
                f.mbr.push((d.path.clone(), first[..440].iter().any(|b| *b != 0), active));
            }
        }
    }
    for n in 0..f.places.len() {
        let p = f.places[n].clone();
        if !["vfat", "ntfs", "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs"].contains(&p.fs.as_str()) {
            continue;
        }
        // Snaps show parts of the root partition at other places.
        let place = p.mounts.iter().filter(|m| m.starts_with('/')).min_by_key(|m| m.len()).map(PathBuf::from);
        let open = if place.is_none() && me { Mounted::look(&p.node, &p.fs).ok() } else { None };
        let Some(dir) = place.clone().or_else(|| open.as_ref().map(|m| m.dir.clone())) else { continue };
        if fs::read_dir(&dir).is_err() {
            continue;
        }
        f.places[n].seen = true;
        if p.esp || p.fs == "vfat" && find(&dir, "EFI").is_some() {
            let mut e = esp(&dir, &p.node);
            e.free = exec("df", &["-B1", "--output=avail", &dir.to_string_lossy()], None, SHORT)
                .ok()
                .and_then(|o| o.stdout.lines().nth(1)?.trim().parse().ok());
            f.esps.push(e);
        } else if p.fs == "ntfs" {
            f.windows.extend(windows(&dir, &p.node));
        } else if let Some(mut l) = linux(&dir, &p.node, &f.places) {
            l.running = place.as_deref() == Some(Path::new("/"));
            f.linux.push(l);
        }
    }
    if f.uefi {
        f.firmware = exec("efibootmgr", &["-v"], None, SHORT).ok().filter(|o| o.success).map(|o| firmware(&o.stdout));
        f.secure = fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            .ok()
            .and_then(|b| b.last().map(|b| *b == 1));
    }
    let clock = exec("timedatectl", &["show", "-p", "LocalRTC", "--value"], None, SHORT).ok().filter(|o| o.success);
    f.local_clock = clock.map(|o| o.stdout.trim() == "yes");
    Ok(f)
}

// ---------------------------------------------------------------- judgement

/// A repair, or a wish about how the PC starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Fix {
    /// Tell the firmware of a loader.
    AddEntry {
        node: String,
        file: String,
        name: String,
    },
    RemoveEntry {
        id: String,
    },
    Order {
        ids: Vec<String>,
    },
    /// Start this one at the next start only.
    Next {
        id: String,
    },
    /// Search all systems again and write the menu anew.
    Menu,
    MenuSettings {
        shown: bool,
        seconds: u32,
        others: bool,
    },
    /// Everything at the top of the menu, in a new order, and what starts by itself. With nothing
    /// in it, the usual order comes back.
    MenuOrder {
        ids: Vec<String>,
        default: String,
    },
    /// Install GRUB again, for the running Linux or another one.
    Grub {
        node: String,
    },
    /// Mount the EFI system partition at every start, as updates of GRUB need it.
    MountEfi {
        node: String,
    },
    /// The loader that a firmware takes if it knows nothing else.
    Fallback {
        node: String,
        file: String,
    },
    /// Switch off a line of fstab.
    Fstab {
        what: String,
    },
    Clock {
        local: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Bad,
    Warn,
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub level: Level,
    pub title: String,
    pub text: String,
    pub fixes: Vec<Fix>,
}

fn short(node: &str) -> &str {
    node.trim_start_matches("/dev/")
}

/// The loaders on an EFI partition that belong to a system: name and file.
fn loaders(e: &Esp) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = Vec::new();
    // The Windows loader first: each new entry is put before the others, so Linux comes out on top.
    if e.files.iter().any(|f| f == WINDOWS_LOADER) {
        all.push(("Windows Boot Manager".into(), WINDOWS_LOADER.into()));
    }
    let folders: HashSet<&str> =
        e.files.iter().filter_map(|f| f.strip_prefix("efi/")?.split_once('/').map(|x| x.0)).collect();
    let mut folders: Vec<_> = folders.into_iter().filter(|f| !["boot", "microsoft"].contains(f)).collect();
    folders.sort_unstable();
    for d in folders {
        let own = ["shimx64.efi", "grubx64.efi", "systemd-bootx64.efi", "shimaa64.efi", "grubaa64.efi"]
            .iter()
            .map(|n| format!("efi/{d}/{n}"));
        if let Some(f) = own.into_iter().find(|f| e.files.contains(f)) {
            all.push((d.to_string(), f));
        }
    }
    all
}

pub fn findings(f: &Facts) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut add = |level, title: String, text: String, fixes: Vec<Fix>| out.push(Finding { level, title, text, fixes });
    let me = f.running();

    if let (true, Some(b)) = (f.uefi, &f.firmware) {
        let known = |node: &str, file: &str| {
            let id = f.place(node).map(|p| p.part_uuid.to_lowercase()).unwrap_or_default();
            b.entries.iter().any(|e| e.part_uuid.as_deref() == Some(&id) && e.file.as_deref() == Some(file))
        };
        let missing: Vec<Fix> = f
            .esps
            .iter()
            .filter(|e| f.place(&e.node).is_some_and(|p| p.esp))
            .flat_map(|e| {
                loaders(e)
                    .into_iter()
                    .filter(|(_, file)| !known(&e.node, file))
                    .map(|(name, file)| Fix::AddEntry { node: e.node.clone(), file, name })
                    .collect::<Vec<_>>()
            })
            .collect();
        if b.order.is_empty() {
            let mut fixes = missing.clone();
            if fixes.is_empty() && !b.entries.is_empty() {
                fixes.push(Fix::Order { ids: b.entries.iter().map(|e| e.id.clone()).collect() });
            }
            let hint = if fixes.is_empty() && !f.complete {
                " Look with the password to see which loaders there are to enter."
            } else {
                ""
            };
            add(
                Level::Bad,
                "The firmware has no start order".into(),
                format!(
                    "It searches for something to start at every start. That works by luck, and can end in the wrong system after an update or with a stick plugged in.{hint} Some firmware does not keep entries: look again after the next start."
                ),
                fixes,
            );
        } else if !missing.is_empty() {
            let names = missing.iter().map(|m| {
                if let Fix::AddEntry { name, node, .. } = m {
                    format!("{name} on {}", short(node))
                } else {
                    String::new()
                }
            });
            add(
                Level::Warn,
                "The firmware does not know every loader".into(),
                format!(
                    "Without an entry it cannot be chosen in the start menu of the firmware: {}.",
                    names.collect::<Vec<_>>().join(", ")
                ),
                missing,
            );
        }
        for e in &b.entries {
            let Some(id) = &e.part_uuid else { continue };
            let gone = match (f.by_part(id), &e.file) {
                (None, _) => Some(
                    "its partition is not on this PC. If it is on a drive that is unplugged now, keep it".to_string(),
                ),
                (Some(p), Some(file)) if f.esp(&p.node).is_some_and(|x| !x.files.contains(file)) => {
                    Some(format!("the file {file} is not on {}", short(&p.node)))
                }
                _ => None,
            };
            if let Some(why) = gone {
                add(
                    Level::Warn,
                    format!("The entry “{}” leads nowhere", e.name),
                    format!("Entry {} of the firmware: {why}.", e.id),
                    vec![Fix::RemoveEntry { id: e.id.clone() }],
                );
            }
            if f.secure == Some(true) && e.file.as_deref().is_some_and(|x| x.ends_with("/grubx64.efi")) {
                add(Level::Warn, format!("“{}” is refused by Secure Boot", e.name), "It starts GRUB directly, without the signed loader before it. Install GRUB again, or switch Secure Boot off in the firmware.".into(), me.map(|l| Fix::Grub { node: l.node.clone() }).into_iter().collect());
            }
        }
        for e in &f.esps {
            let Some((_, file)) = loaders(e).into_iter().next_back() else { continue };
            if !e.files.iter().any(|x| x == "efi/boot/bootx64.efi" || x == "efi/boot/bootaa64.efi") {
                add(Level::Info, format!("{} has no loader for emergencies", short(&e.node)), "A firmware that forgot its entries starts EFI/BOOT/BOOTX64.EFI. A copy there keeps the PC starting.".into(), vec![Fix::Fallback { node: e.node.clone(), file }]);
            }
        }
    }
    if f.uefi && f.firmware.is_none() {
        add(
            Level::Info,
            "The entries of the firmware cannot be read".into(),
            "Install the program efibootmgr to see and repair them.".into(),
            vec![],
        );
    }

    for e in &f.esps {
        for (folder, id) in &e.grubs {
            if !f.places.iter().any(|p| p.uuid.eq_ignore_ascii_case(id)) {
                let fixes = f
                    .linux
                    .iter()
                    .filter(|l| l.tools && format!("efi/{}", l.id) == *folder)
                    .map(|l| Fix::Grub { node: l.node.clone() })
                    .collect();
                add(
                    Level::Bad,
                    format!("GRUB on {} looks for a partition that is gone", short(&e.node)),
                    format!(
                        "The loader in {folder} searches the file system {id} for its menu. It ends at the prompt “grub>”. This happens when a partition was formatted or deleted."
                    ),
                    fixes,
                );
            }
        }
        if e.free.is_some_and(|b| b < 10 << 20) {
            add(
                Level::Warn,
                format!("The EFI partition {} is almost full", short(&e.node)),
                "Updates of Windows, GRUB and the firmware need some room on it.".into(),
                vec![],
            );
        }
    }

    for l in &f.linux {
        let place = short(&l.node);
        if l.kernels == 0 && f.place(&l.node).is_some_and(|p| p.seen) && l.running {
            add(
                Level::Bad,
                format!("{} has no kernel in /boot", l.name),
                "It will not start again. Install the kernel package before the next start.".into(),
                vec![],
            );
        }
        if f.uefi && l.tools && l.uefi {
            let all_seen = f.places.iter().filter(|p| p.esp).all(|p| p.seen);
            let has = f.esps.iter().any(|e| e.files.iter().any(|x| x.starts_with(&format!("efi/{}/", l.id))));
            if all_seen && !has {
                add(
                    Level::Bad,
                    format!("{} ({place}) has no loader", l.name),
                    "No EFI partition holds its GRUB, so it only starts through another system's menu, if at all."
                        .into(),
                    vec![Fix::Grub { node: l.node.clone() }],
                );
            }
            if l.running
                && !l.efi_mount
                && let Some(p) = f.esp_for(&l.node)
            {
                add(
                    Level::Warn,
                    "The EFI partition is not mounted".into(),
                    format!(
                        "Updates of GRUB go to /boot/efi. Without {} there they never reach the loader, and one day the two do not fit together.",
                        short(&p.node)
                    ),
                    vec![Fix::MountEfi { node: p.node.clone() }],
                );
            }
        }
        if !f.uefi
            && l.running
            && l.tools
            && l.bios
            && let Some(disk) = f.place(&l.node).map(|p| &p.disk)
            && f.mbr.iter().any(|(d, code, _)| d == disk && !code)
        {
            add(
                Level::Bad,
                format!("{} has no program in its first sector", short(disk)),
                "An old BIOS cannot start from it.".into(),
                vec![Fix::Grub { node: l.node.clone() }],
            );
        }
        for (what, at) in &l.lost {
            let fixes = if l.running && at != "/" { vec![Fix::Fstab { what: what.clone() }] } else { vec![] };
            add(
                Level::Bad,
                format!("{} waits for a file system that is gone", l.name),
                format!(
                    "{what} belongs at {at}. The start hangs for a minute and a half or ends in the emergency mode. Plug the drive in, or switch the line off."
                ),
                fixes,
            );
        }
        let (true, Some(m)) = (l.running, &l.menu) else { continue };
        let win = m.titles.iter().any(|t| t.contains("Windows"));
        let mut absent: Vec<String> = f
            .linux
            .iter()
            .filter(|o| !o.running && f.place(&o.node).is_some_and(|p| !m.starts.contains(&p.uuid)))
            .map(|o| format!("{} on {}", o.name, short(&o.node)))
            .collect();
        if !win && let Some(w) = f.windows.first() {
            absent.push(format!("Windows on {}", short(&w.node)));
        }
        if !absent.is_empty() {
            let (text, fixes) = if !l.prober {
                ("Install the package os-prober, which finds other systems.".to_string(), vec![])
            } else if m.alone {
                (
                    "GRUB is told not to search for other systems.".into(),
                    vec![Fix::MenuSettings { shown: true, seconds: m.seconds.unwrap_or(10).max(5), others: true }],
                )
            } else {
                ("The menu was written before the system was there. Write it anew.".into(), vec![Fix::Menu])
            };
            add(
                Level::Warn,
                "GRUB's menu does not show every system".into(),
                format!("Missing: {}. {text}", absent.join(", ")),
                fixes,
            );
        }
        let others = !f.windows.is_empty() || f.linux.len() > 1 || win;
        if others && !m.shown {
            add(
                Level::Warn,
                "GRUB's menu is hidden".into(),
                "Other systems can only be chosen by holding Shift or pressing Esc at the right moment.".into(),
                vec![Fix::MenuSettings { shown: true, seconds: m.seconds.unwrap_or(10).max(5), others: !m.alone }],
            );
        }
        let gone: Vec<_> =
            m.starts.iter().filter(|id| !f.places.iter().any(|p| p.uuid.eq_ignore_ascii_case(id))).collect();
        if !gone.is_empty() {
            add(Level::Warn, "GRUB's menu has entries that lead nowhere".into(), "They start from partitions that are no longer on this PC. If they are on a drive that is unplugged now, plug it in first.".into(), vec![Fix::Menu]);
        }
    }

    let all_seen = f.places.iter().filter(|p| p.esp).all(|p| p.seen);
    for w in &f.windows {
        let place = short(&w.node);
        if w.uefi && f.uefi && all_seen {
            let own = f.esps.iter().find(|e| e.files.iter().any(|x| x == WINDOWS_LOADER));
            let how = "Linux cannot make them. Start the PC from a Windows stick (Boot stick makes one), choose Repair, then the command prompt, give the EFI partition the letter S with diskpart, and enter: bcdboot C:\\Windows /s S: /f UEFI";
            match own {
                None => add(
                    Level::Bad,
                    format!("Windows on {place} has no loader"),
                    format!("Its start files are on no EFI partition. {how}"),
                    vec![],
                ),
                Some(e) if !e.bcd => add(
                    Level::Bad,
                    format!("Windows on {place} lost its start list"),
                    format!("The file BCD is missing on {}. {how}", short(&e.node)),
                    vec![],
                ),
                _ => {}
            }
        }
        if w.asleep {
            add(Level::Warn, format!("Windows on {place} is not shut down completely"), "It sleeps, or used its fast start. Changing its files from Linux can damage them, so they are opened for reading only. In Windows choose Restart instead, or switch the fast start off for good with: powercfg /h off".into(), vec![]);
        }
    }
    if !f.uefi && f.esps.iter().any(|e| e.files.iter().any(|x| x == WINDOWS_LOADER)) {
        add(Level::Warn, "The systems start in different ways".into(), "This Linux was started the old BIOS way. A GRUB started like that cannot start a Windows that uses UEFI. Set the firmware to UEFI only.".into(), vec![]);
    }
    if !(f.windows.is_empty()
        && !me.and_then(|l| l.menu.as_ref()).is_some_and(|m| m.titles.iter().any(|t| t.contains("Windows"))))
        && f.local_clock == Some(false)
    {
        add(Level::Info, "Linux and Windows read the clock differently".into(), "After a change of system the time can be some hours wrong until it is fetched from the internet. Linux can keep the clock the way Windows does. In the two weeks around a change of summer time it may then be an hour off.".into(), vec![Fix::Clock { local: true }]);
    }
    out.sort_by_key(|f| f.level);
    out
}

/// What a repair will do. This also refuses what does not fit the facts, before and as administrator.
pub fn say(fix: &Fix, f: &Facts) -> Result<String> {
    let firmware = || f.firmware.as_ref().context("the entries of the firmware cannot be read");
    let entry =
        |id: &str| firmware()?.entries.iter().find(|e| e.id == id).with_context(|| format!("there is no entry {id}"));
    let me = || f.running().context("the running Linux was not found");
    let on = |node: &str, file: &str| -> Result<()> {
        let e = f.esp(node).with_context(|| format!("{node} was not read as an EFI partition"))?;
        ensure!(e.files.iter().any(|x| x == file), "{file} is not on {node}");
        Ok(())
    };
    Ok(match fix {
        Fix::AddEntry { node, file, name } => {
            firmware()?;
            on(node, file)?;
            ensure!(f.place(node).is_some_and(|p| p.number > 0), "{node} is no partition");
            ensure!(
                !name.is_empty() && name.len() <= 60 && !name.chars().any(char::is_control) && !name.starts_with('-'),
                "this name cannot be used"
            );
            format!("Enter “{name}” ({file} on {}) in the firmware, before the others", short(node))
        }
        Fix::RemoveEntry { id } => {
            format!("Remove the entry “{}” ({id}) from the firmware. No file is deleted", entry(id)?.name)
        }
        Fix::Order { ids } => {
            let mut names = Vec::new();
            for id in ids {
                names.push(entry(id)?.name.clone());
            }
            ensure!(
                !ids.is_empty() && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
                "an entry is there twice"
            );
            format!("Let the firmware try in this order: {}", names.join(", "))
        }
        Fix::Next { id } => format!("Start “{}” at the next start, once", entry(id)?.name),
        Fix::Menu => {
            ensure!(me()?.tools, "update-grub is not installed");
            "Search all systems and write GRUB's menu anew".into()
        }
        Fix::MenuSettings { shown, seconds, others } => {
            ensure!(me()?.tools, "update-grub is not installed");
            ensure!(*seconds <= 300, "wait at most 300 seconds");
            let how = if *shown { "Show GRUB's menu" } else { "Hide GRUB's menu" };
            format!(
                "{how} for {seconds} seconds, {} other systems, and write it anew",
                if *others { "search for" } else { "do not search for" }
            )
        }
        Fix::MenuOrder { ids, default } => {
            let l = me()?;
            let m = l.menu.as_ref().filter(|_| l.tools).context("update-grub is not installed")?;
            if ids.is_empty() {
                ensure!(m.ordered, "the order is the usual one");
                return Ok("Give GRUB's menu its usual order back, with the first entry starting by itself".into());
            }
            let title = |id: &str| {
                m.units
                    .iter()
                    .find(|u| u.id == id)
                    .map(|u| u.title.as_str())
                    .with_context(|| format!("there is no entry {id} in the menu. Look again"))
            };
            let own: HashSet<&str> = m.units.iter().map(|u| u.id.as_str()).collect();
            let new: HashSet<&str> = ids.iter().map(String::as_str).collect();
            ensure!(own == new && ids.len() == new.len(), "the menu was changed in the meantime. Look again");
            ensure!(!ids.iter().any(|i| i.contains(['\'', '\n', '\\'])), "a name in the menu cannot be kept");
            ensure!(
                m.units.iter().all(|u| script_name(&u.script)),
                "a script in /etc/grub.d has a name that cannot be used"
            );
            let names = ids.iter().map(|i| title(i)).collect::<Result<Vec<_>>>()?;
            ensure!(!default.starts_with("script:"), "“{}” cannot start by itself", title(default)?);
            format!("Order GRUB's menu: {}. “{}” starts by itself", names.join(", "), title(default)?)
        }
        Fix::Grub { node } => {
            let l = f.linux.iter().find(|l| l.node == *node).with_context(|| format!("there is no Linux on {node}"))?;
            ensure!(
                l.tools,
                "{} has no grub-install and update-grub. Its own way to repair the loader is needed",
                l.name
            );
            ensure!(
                !l.id.is_empty() && l.id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
                "the name of this system cannot be used"
            );
            if f.uefi {
                ensure!(l.uefi, "the package grub-efi of {} is missing", l.name);
                let e = f.esp_for(node).context("there is no EFI system partition. Make one under Partitions first")?;
                format!(
                    "Install the GRUB of {} ({}) on {} and enter it in the firmware, then write its menu anew",
                    l.name,
                    short(node),
                    short(&e.node)
                )
            } else {
                ensure!(l.bios, "the package grub-pc of {} is missing", l.name);
                format!(
                    "Install the GRUB of {} on {} for the BIOS, then write its menu anew",
                    l.name,
                    short(&f.place(node).context("no place")?.disk)
                )
            }
        }
        Fix::MountEfi { node } => {
            ensure!(!me()?.efi_mount, "it is in /etc/fstab already");
            let p = f
                .place(node)
                .filter(|p| p.esp && p.fs == "vfat" && !p.uuid.is_empty())
                .context("that is no EFI partition")?;
            format!("Add {} to /etc/fstab at /boot/efi, and mount it now", short(&p.node))
        }
        Fix::Fallback { node, file } => {
            on(node, file)?;
            ensure!(
                !f.esp(node)
                    .is_some_and(|e| e.files.iter().any(|x| x.starts_with("efi/boot/boot") && x.contains("64."))),
                "there is one already"
            );
            format!("Copy the loader {file} to EFI/BOOT on {}", short(node))
        }
        Fix::Fstab { what } => {
            let l = me()?
                .lost
                .iter()
                .find(|l| l.0 == *what && l.1 != "/")
                .context("there is no such line, or its file system is there")?;
            format!("Switch off the line for {} in /etc/fstab", l.1)
        }
        Fix::Clock { local } => format!(
            "Keep the clock of the PC in {}",
            if *local { "local time, like Windows" } else { "world time (UTC)" }
        ),
    })
}

// ---------------------------------------------------------------- repairs, as administrator

/// Set a value in a file such as /etc/default/grub, in place of the last one.
fn set(text: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let line = format!("{key}={value}");
    match lines.iter().rposition(|l| l.trim_start().starts_with(&format!("{key}="))) {
        Some(n) => lines[n] = line,
        None => lines.push(line),
    }
    lines.join("\n") + "\n"
}

/// Write a file so that a power cut leaves the old one or the new one.
fn put(path: &Path, text: &str) -> Result<()> {
    let new = path.with_extension("system-monitor-new");
    let mut f = fs::File::create(&new)?;
    f.write_all(text.as_bytes())?;
    fs::set_permissions(&new, fs::metadata(path)?.permissions())?;
    f.sync_all()?;
    fs::rename(new, path)?;
    Ok(())
}

/// Places that are mounted for a while, last first.
#[derive(Default)]
struct Borrowed(Vec<PathBuf>, Option<PathBuf>);
impl Borrowed {
    fn mount(&mut self, args: &[&str], at: &Path) -> Result<()> {
        let place = at.to_string_lossy();
        let mut all = args.to_vec();
        all.push(&place);
        let done = exec("mount", &all, None, SHORT)?;
        ensure!(done.success, "cannot mount {}: {}", args.last().unwrap_or(&""), done.stderr.trim());
        self.0.push(at.into());
        Ok(())
    }
}
impl Drop for Borrowed {
    fn drop(&mut self) {
        let mut all = true;
        for p in self.0.iter().rev() {
            all &= exec("umount", &["-R", &p.to_string_lossy()], None, LONG).is_ok_and(|o| o.success);
        }
        // Never remove a folder while something is still mounted in it. This takes empty ones only.
        if let (true, Some(d)) = (all, &self.1) {
            let _ = fs::remove_dir(d);
        }
    }
}

struct Doer<'a> {
    f: Facts,
    p: Progress,
    tell: &'a mut dyn FnMut(&Progress),
    keep: PathBuf,
}

impl Doer<'_> {
    fn note(&mut self, text: &str) {
        self.p.log.extend(text.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(String::from));
        (self.tell)(&self.p);
    }
    fn run(&mut self, program: &str, args: &[&str]) -> Result<()> {
        self.note(&format!("$ {program} {}", args.join(" ")));
        let done = exec(program, args, None, LONG).with_context(|| format!("cannot start {program}"))?;
        self.note(&done.stdout);
        self.note(&done.stderr);
        ensure!(done.success, "{program}: {}", done.stderr.trim().lines().last().unwrap_or("it failed"));
        Ok(())
    }

    /// Copies of all that repairs can change.
    fn back_up(&mut self) -> Result<()> {
        fs::create_dir_all(&self.keep)?;
        for (from, to) in
            [("/etc/default/grub", "default-grub"), ("/etc/fstab", "fstab"), ("/boot/grub/grub.cfg", "grub.cfg")]
        {
            if Path::new(from).exists() {
                fs::copy(from, self.keep.join(to))?;
            }
        }
        if Path::new("/etc/grub.d").is_dir() {
            self.run("cp", &["-a", "/etc/grub.d", &self.keep.join("grub.d").to_string_lossy()])?;
        }
        if self.f.uefi
            && let Ok(o) = exec("efibootmgr", &["-v"], None, SHORT)
        {
            fs::write(self.keep.join("firmware.txt"), o.stdout)?;
        }
        let keep = self.keep.display().to_string();
        self.note(&format!("Copies of the old files are in {keep}"));
        Ok(())
    }

    /// A partition for writing: where it is mounted already, or at a place of its own.
    fn open(&self, node: &str) -> Result<(PathBuf, Option<Mounted>)> {
        let p = self.f.place(node).context("no such partition")?;
        if let Some(m) = p.mounts.iter().find(|m| m.starts_with('/')) {
            return Ok((m.into(), None));
        }
        let m = Mounted::node(node)?;
        Ok((m.dir.clone(), Some(m)))
    }

    fn back_up_efi(&mut self, dir: &Path, node: &str) -> Result<()> {
        let to = self.keep.join(format!("efi-{}", short(node)));
        if to.exists() {
            return Ok(());
        }
        let Some(from) = find(dir, "EFI") else { return Ok(()) };
        self.run("cp", &["-r", &from.to_string_lossy(), &to.to_string_lossy()])
    }

    fn fix(&mut self, fix: &Fix) -> Result<()> {
        match fix {
            Fix::AddEntry { node, file, name } => {
                let p = self.f.place(node).context("no such partition")?;
                let (disk, number) = (p.disk.clone(), p.number.to_string());
                let file = format!("\\{}", file.replace('/', "\\"));
                self.run(
                    "efibootmgr",
                    &["--create", "--disk", &disk, "--part", &number, "--loader", &file, "--label", name],
                )
            }
            Fix::RemoveEntry { id } => self.run("efibootmgr", &["--bootnum", id, "--delete-bootnum"]),
            Fix::Order { ids } => self.run("efibootmgr", &["--bootorder", &ids.join(",")]),
            Fix::Next { id } => self.run("efibootmgr", &["--bootnext", id]),
            Fix::Menu => self.run("update-grub", &[]),
            Fix::MenuSettings { shown, seconds, others } => {
                let path = Path::new("/etc/default/grub");
                let mut text = fs::read_to_string(path)?;
                text = set(&text, "GRUB_TIMEOUT_STYLE", if *shown { "menu" } else { "hidden" });
                text = set(&text, "GRUB_TIMEOUT", &seconds.to_string());
                text = set(&text, "GRUB_DISABLE_OS_PROBER", if *others { "false" } else { "true" });
                put(path, &text)?;
                self.run("update-grub", &[])
            }
            Fix::MenuOrder { ids, default } => self.order(ids, default),
            Fix::Grub { node } => self.grub(node),
            Fix::MountEfi { node } => {
                let uuid = self.f.place(node).context("no such partition")?.uuid.clone();
                let path = Path::new("/etc/fstab");
                let text = fs::read_to_string(path)?;
                put(path, &format!("{}\nUUID={uuid}  /boot/efi  vfat  umask=0077,nofail  0  1\n", text.trim_end()))?;
                fs::create_dir_all("/boot/efi")?;
                let _ = exec("systemctl", &["daemon-reload"], None, SHORT);
                self.run("mount", &["/boot/efi"])
            }
            Fix::Fallback { node, file } => {
                let (dir, open) = self.open(node)?;
                self.back_up_efi(&dir, node)?;
                fallback(&dir, file)?;
                open.map_or(Ok(()), Mounted::close)
            }
            Fix::Fstab { what } => {
                let path = Path::new("/etc/fstab");
                put(path, &switch_off(&fs::read_to_string(path)?, what))?;
                let _ = exec("systemctl", &["daemon-reload"], None, SHORT);
                Ok(())
            }
            Fix::Clock { local } => self.run("timedatectl", &["set-local-rtc", if *local { "1" } else { "0" }]),
        }
    }

    /// The scripts in /etc/grub.d that make entries, and whether they run by themselves.
    fn order(&mut self, ids: &[String], default: &str) -> Result<()> {
        let m = self.f.running().and_then(|l| l.menu.clone()).context("there is no menu")?;
        let (dir, settings) = (Path::new("/etc/grub.d"), Path::new("/etc/default/grub"));
        let old = fs::read_to_string(settings)?;
        let before = fs::read_to_string(ORDER).ok();
        let mut scripts: Vec<String> = m.units.iter().map(|u| u.script.clone()).collect();
        // It may find a system only later.
        let probers = fs::read_dir(dir)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        scripts.extend(probers.filter(|n| n.ends_with("_os-prober")));
        scripts.sort();
        scripts.dedup();
        scripts.retain(|s| dir.join(s).is_file() && script_name(s));
        if ids.is_empty() {
            arrange(dir, &scripts, None)?;
            put(settings, &set(&old, "GRUB_DEFAULT", "0"))?;
            return self.run("update-grub", &[]);
        }
        arrange(dir, &scripts, Some(&order_script(&scripts, ids)))?;
        let ended = put(settings, &set(&old, "GRUB_DEFAULT", &format!("'{default}'")))
            .and_then(|()| self.run("update-grub", &[]))
            .and_then(|()| {
                let now = units(&fs::read_to_string("/boot/grub/grub.cfg")?);
                ensure!(now.iter().map(|u| &u.id).eq(ids), "the new menu is not as it was asked for");
                Ok(())
            });
        if let Err(e) = ended {
            arrange(dir, &scripts, before.as_deref())?;
            put(settings, &old)?;
            self.run("update-grub", &[])
                .context("the old menu could not be written again. Its copy is in the folder above")?;
            return Err(e.context("the old order is back"));
        }
        Ok(())
    }

    fn grub(&mut self, node: &str) -> Result<()> {
        let l = self.f.linux.iter().find(|l| l.node == node).context("no such system")?.clone();
        let place = self.f.place(node).context("no such partition")?.clone();
        let mut lent = Borrowed::default();
        let mut base = PathBuf::from("/");
        if !l.running {
            // Its own programs do it, as if it were running.
            base = PathBuf::from(format!("/run/system-monitor-root-{}", std::process::id()));
            fs::create_dir(&base)?;
            lent.1 = Some(base.clone());
            lent.mount(&[node], &base)?;
            for d in ["dev", "proc", "sys"] {
                lent.mount(&["--rbind", "--make-rslave", &format!("/{d}")], &base.join(d))?;
            }
            // Not all of /run, since this very place lies in it.
            let udev = base.join("run/udev");
            fs::create_dir_all(&udev)?;
            lent.mount(&["--bind", "/run/udev"], &udev)?;
        }
        let mut args = vec!["--recheck".to_string()];
        if self.f.uefi {
            let e = self.f.esp_for(node).context("there is no EFI system partition")?.clone();
            let (dir, open) = self.open(&e.node)?;
            self.back_up_efi(&dir, &e.node)?;
            drop(open);
            let at = base.join("boot/efi");
            if !e.mounts.iter().any(|m| Path::new(m) == at) {
                fs::create_dir_all(&at)?;
                lent.mount(&[&e.node], &at)?;
            }
            let target = if cfg!(target_arch = "aarch64") { "arm64-efi" } else { "x86_64-efi" };
            args.extend([
                format!("--target={target}"),
                "--efi-directory=/boot/efi".into(),
                format!("--bootloader-id={}", l.id),
            ]);
        } else {
            args.extend(["--target=i386-pc".into(), place.disk]);
        }
        let mut both = vec![args];
        both.push(Vec::new());
        for (program, args) in ["grub-install", "update-grub"].into_iter().zip(&both) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            if l.running {
                self.run(program, &args)?;
            } else {
                let dir = base.to_string_lossy().into_owned();
                self.run("chroot", &[&[dir.as_str(), program], &args[..]].concat())?;
            }
        }
        Ok(())
    }
}

/// Copy a loader to where every firmware looks. What starts through shim needs its neighbours.
fn fallback(dir: &Path, file: &str) -> Result<()> {
    let from = find(dir, file).context("the loader is gone")?;
    let to = find(dir, "EFI").context("there is no EFI folder")?.join("BOOT");
    let to = find(dir, "EFI/BOOT").unwrap_or(to);
    fs::create_dir_all(&to)?;
    let arch = if file.contains("aa64") { "AA64" } else { "X64" };
    if let (true, Some(own)) = (file.contains("/shim"), from.parent()) {
        // shim would run fbx64.efi, which writes entries anew, so only GRUB and the key manager go along.
        for n in [format!("grub{}.efi", arch.to_lowercase()), format!("mm{}.efi", arch.to_lowercase())] {
            if let Some(f) = find(own, &n) {
                fs::copy(f, to.join(n))?;
            }
        }
    }
    fs::copy(from, to.join(format!("BOOT{arch}.EFI")))?;
    Ok(())
}

fn script_name(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_-+.".contains(c))
}

fn order_script(scripts: &[String], ids: &[String]) -> String {
    format!("#!/bin/sh\nscripts='{}'\norder='{}'\n{}", scripts.join(" "), ids.join("\n"), include_str!("grub-order.sh"))
}

/// Whether the system may run a file.
#[cfg(unix)]
fn runs(file: &Path, yes: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(file, fs::Permissions::from_mode(if yes { 0o755 } else { 0o644 }))
}
#[cfg(not(unix))]
fn runs(_: &Path, _: bool) -> std::io::Result<()> {
    Ok(())
}

/// Let one script stand for the others, or let them run by themselves again.
fn arrange(dir: &Path, scripts: &[String], own: Option<&str>) -> Result<()> {
    let at = dir.join(Path::new(ORDER).file_name().context("no name")?);
    if let Some(text) = own {
        fs::write(&at, text)?;
        runs(&at, true)?;
    }
    for s in scripts.iter().map(|s| dir.join(s)) {
        runs(&s, own.is_none())?;
    }
    if own.is_none() && at.exists() {
        fs::remove_file(at)?;
    }
    Ok(())
}

fn switch_off(fstab: &str, what: &str) -> String {
    let off = |l: &str| {
        if l.split_whitespace().next() == Some(what) {
            format!("# switched off by System Monitor: {l}")
        } else {
            l.into()
        }
    };
    fstab.lines().map(off).collect::<Vec<_>>().join("\n") + "\n"
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub fixes: Vec<Fix>,
}

/// The part that has the rights of the administrator. Prints lines of JSON.
pub fn serve(look: bool) -> Result<()> {
    let print = |v: Value| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    };
    if look {
        print(json!({ "facts": facts()? }));
        return Ok(());
    }
    ensure!(root(), "this takes the rights of the administrator");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let work: Work = serde_json::from_str(&line).context("no work was given")?;
    let f = facts()?;
    // What was allowed is looked at again: the page may show old facts.
    let steps = work.fixes.iter().map(|x| say(x, &f)).collect::<Result<Vec<_>>>()?;
    let time = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let mut tell = |p: &Progress| print(json!({ "now": p }));
    let mut d = Doer {
        f,
        p: Progress { path: "start-up".into(), steps, ..Progress::default() },
        tell: &mut tell,
        keep: Path::new(BACKUPS).join(time.to_string()),
    };
    let mut ended = d.back_up().context("the old files could not be copied, so nothing was changed");
    for (n, x) in work.fixes.iter().enumerate() {
        if ended.is_err() {
            break;
        }
        d.p.step = n;
        d.note("");
        ended = d.fix(x);
    }
    d.p.state = if ended.is_ok() { State::Done } else { State::Failed };
    d.p.step += usize::from(ended.is_ok());
    d.p.problem = ended.err().map(|e| format!("{e:#}"));
    d.note("");
    print(json!({ "facts": facts()? }));
    Ok(())
}

// ---------------------------------------------------------------- for the page

#[derive(Default)]
pub struct Starter {
    /// What the administrator saw.
    seen: Mutex<Option<Facts>>,
    now: Mutex<Option<Progress>>,
}

impl Starter {
    /// Fresh facts; where they stay hidden, those that the administrator saw.
    pub fn facts(&self) -> Result<Facts> {
        let mut f = facts()?;
        if let Some(old) = lock(&self.seen).as_ref() {
            let same = |a: &Facts, b: &Facts| {
                a.places.iter().map(|p| (&p.node, &p.uuid)).eq(b.places.iter().map(|p| (&p.node, &p.uuid)))
            };
            if same(&f, old) {
                merge(&mut f, old);
            }
        }
        Ok(f)
    }
    pub fn state(&self) -> Option<Progress> {
        lock(&self.now).clone()
    }
    pub fn view(&self) -> Result<Value> {
        let f = self.facts()?;
        let all: Vec<Value> = findings(&f)
            .into_iter()
            .map(|x| {
                let steps: Vec<_> = x.fixes.iter().map(|s| say(s, &f).unwrap_or_else(|e| format!("{e:#}"))).collect();
                json!({ "finding": x, "steps": steps })
            })
            .collect();
        Ok(json!({ "facts": f, "findings": all, "now": self.state() }))
    }
    /// The steps of these repairs, or why not.
    pub fn steps(&self, fixes: &[Fix]) -> Result<Vec<String>> {
        ensure!(!fixes.is_empty() && fixes.len() <= 40, "nothing was chosen");
        let f = self.facts()?;
        fixes.iter().map(|x| say(x, &f)).collect()
    }
    /// Look with the rights of the administrator, or repair.
    pub fn start(self: Arc<Self>, fixes: Vec<Fix>) -> Result<()> {
        let look = fixes.is_empty();
        let steps =
            if look { vec!["Look into all partitions. Nothing is changed".into()] } else { self.steps(&fixes)? };
        {
            let mut now = lock(&self.now);
            ensure!(!now.as_ref().is_some_and(|p| p.state == State::Running), "another repair is still running");
            *now = Some(Progress { path: "start-up".into(), steps, ..Progress::default() });
        }
        std::thread::spawn(move || {
            let ended = serde_json::to_string(&Work { fixes }).map_err(Into::into).and_then(|w| {
                helped(
                    &["startup", if look { "--look" } else { "--feed" }],
                    &(w + "\n"),
                    &AtomicBool::new(false),
                    &mut |l| {
                        let mut v: Value = serde_json::from_str(l).context("the helper gave an unexpected answer")?;
                        if v["now"].is_object() {
                            *lock(&self.now) = Some(serde_json::from_value(v["now"].take())?);
                        } else if v["facts"].is_object() {
                            *lock(&self.seen) = Some(serde_json::from_value(v["facts"].take())?);
                        }
                        Ok(())
                    },
                )
            });
            if let Some(p) = lock(&self.now).as_mut() {
                match ended {
                    Err(e) if p.problem.is_none() => (p.state, p.problem) = (State::Failed, Some(format!("{e:#}"))),
                    Ok(()) if look => (p.state, p.step) = (State::Done, 1),
                    Ok(()) if p.state == State::Running => {
                        (p.state, p.problem) = (State::Failed, Some("the helper ended early".into()))
                    }
                    _ => {}
                }
            }
        });
        Ok(())
    }
}

/// Add what only the administrator saw.
fn merge(f: &mut Facts, old: &Facts) {
    for p in &mut f.places {
        let new = !p.seen && old.place(&p.node).is_some_and(|o| o.seen);
        if !new {
            continue;
        }
        p.seen = true;
        f.esps.extend(old.esp(&p.node).cloned());
        f.linux.extend(old.linux.iter().find(|l| l.node == p.node).map(|l| Linux { running: false, ..l.clone() }));
        f.windows.extend(old.windows.iter().find(|w| w.node == p.node).cloned());
    }
    f.mbr.clone_from(&old.mbr);
    f.complete = true;
    f.read = old.read;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree(PathBuf);
    impl Tree {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let dir = std::env::temp_dir().join(format!("system-monitor-startup-{name}-{}", std::process::id()));
            for (f, text) in files {
                let f = dir.join(f);
                fs::create_dir_all(f.parent().unwrap()).unwrap();
                fs::write(f, text).unwrap();
            }
            Self(dir)
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const LISTED: &str = "BootCurrent: 0001\nTimeout: 1 seconds\nBootOrder: 0001,0000,0003\n\
Boot0000* Windows Boot Manager\tHD(1,GPT,AAAA0000-1111-2222-3333-444455556666,0x800,0x32000)/File(\\EFI\\MICROSOFT\\BOOT\\BOOTMGFW.EFI)WINDOWS.........x...B.C.D\n\
Boot0001* ubuntu\tHD(1,GPT,aaaa0000-1111-2222-3333-444455556666,0x800,0x32000)/\\EFI\\ubuntu\\shimx64.efi\n\
Boot0003  EFI USB Device\tRC\n";

    fn place(node: &str, fs: &str, uuid: &str) -> Place {
        let (disk, number) = node.split_at(node.len() - 1);
        Place {
            node: node.into(),
            disk: disk.into(),
            number: number.parse().unwrap(),
            fs: fs.into(),
            uuid: uuid.into(),
            seen: true,
            ..Place::default()
        }
    }
    /// Windows and Ubuntu on one drive, and nothing wrong.
    fn good() -> Facts {
        let mut efi = place("/dev/sda1", "vfat", "0BEA-06BB");
        (efi.esp, efi.part_uuid) = (true, "aaaa0000-1111-2222-3333-444455556666".into());
        let menu = Menu {
            titles: vec!["Ubuntu".into(), "Windows Boot Manager (on /dev/sda1)".into()],
            starts: vec!["3550ebdb-root".into()],
            shown: true,
            seconds: Some(10),
            alone: false,
            ..Menu::default()
        };
        Facts {
            uefi: true,
            secure: Some(true),
            firmware: Some(firmware(LISTED)),
            places: vec![efi, place("/dev/sda2", "ntfs", "4C7ED5AE"), place("/dev/sda3", "ext4", "3550ebdb-root")],
            esps: vec![Esp {
                node: "/dev/sda1".into(),
                files: ["efi/boot/bootx64.efi", WINDOWS_LOADER, "efi/ubuntu/grubx64.efi", "efi/ubuntu/shimx64.efi"]
                    .map(String::from)
                    .to_vec(),
                bcd: true,
                free: Some(1 << 28),
                grubs: vec![("efi/ubuntu".into(), "3550ebdb-root".into())],
            }],
            linux: vec![Linux {
                node: "/dev/sda3".into(),
                name: "Ubuntu 24.04".into(),
                running: true,
                id: "ubuntu".into(),
                kernels: 2,
                menu: Some(menu),
                tools: true,
                uefi: true,
                prober: true,
                efi_mount: true,
                ..Linux::default()
            }],
            windows: vec![WindowsAt { node: "/dev/sda2".into(), uefi: true, asleep: false }],
            local_clock: Some(true),
            complete: true,
            ..Facts::default()
        }
    }
    /// The only finding, and that each of its repairs can be explained.
    fn only(f: &Facts) -> Finding {
        let all = findings(f);
        assert_eq!(all.len(), 1, "{all:#?}");
        for x in &all[0].fixes {
            say(x, f).unwrap();
        }
        all.into_iter().next().unwrap()
    }

    #[test]
    fn entries_of_the_firmware() {
        let f = firmware(LISTED);
        assert_eq!((f.order.len(), f.current.as_deref(), f.entries.len()), (3, Some("0001"), 3));
        assert_eq!(f.entries[0].file.as_deref(), Some(WINDOWS_LOADER));
        assert_eq!(f.entries[1].file.as_deref(), Some("efi/ubuntu/shimx64.efi"));
        assert_eq!(f.entries[0].part_uuid, f.entries[1].part_uuid);
        assert!(!f.entries[2].active && f.entries[2].file.is_none());
        assert!(firmware("BootCurrent: 0000\nNo BootOrder is set; firmware will attempt recovery").order.is_empty());
    }

    #[test]
    fn nothing_is_wrong_with_a_good_pc() {
        assert_eq!(findings(&good()), []);
    }

    #[test]
    fn a_firmware_that_forgot_everything() {
        let mut f = good();
        f.firmware = Some(Firmware::default());
        let x = only(&f);
        assert_eq!(x.level, Level::Bad);
        // Linux is entered last, and so comes out first.
        let names: Vec<_> =
            x.fixes.iter().map(|x| if let Fix::AddEntry { name, .. } = x { name.as_str() } else { "" }).collect();
        assert_eq!(names, ["Windows Boot Manager", "ubuntu"]);
    }

    #[test]
    fn what_breaks_when_partitions_change() {
        let mut f = good();
        f.firmware.as_mut().unwrap().entries.push(Entry {
            id: "0007".into(),
            name: "old".into(),
            part_uuid: Some("dead".into()),
            ..Entry::default()
        });
        assert_eq!(only(&f).fixes, [Fix::RemoveEntry { id: "0007".into() }]);

        let mut f = good();
        f.esps[0].grubs[0].1 = "gone-uuid".into();
        assert_eq!(only(&f).fixes, [Fix::Grub { node: "/dev/sda3".into() }]);

        let mut f = good();
        f.linux[0].lost = vec![("UUID=9".into(), "/data".into())];
        assert_eq!(only(&f).fixes, [Fix::Fstab { what: "UUID=9".into() }]);
        // Without the root there is nothing to switch off.
        f.linux[0].lost[0].1 = "/".into();
        assert_eq!(only(&f).fixes, []);
        assert!(say(&Fix::Fstab { what: "UUID=9".into() }, &f).is_err());
    }

    #[test]
    fn what_windows_and_linux_do_to_each_other() {
        let mut f = good();
        f.linux[0].menu.as_mut().unwrap().titles.pop();
        assert_eq!(only(&f).fixes, [Fix::Menu]);
        f.linux[0].menu.as_mut().unwrap().alone = true;
        assert_eq!(only(&f).fixes, [Fix::MenuSettings { shown: true, seconds: 10, others: true }]);

        let mut f = good();
        f.windows[0].asleep = true;
        assert!(only(&f).text.contains("powercfg"));
        let mut f = good();
        f.local_clock = Some(false);
        assert_eq!(only(&f).level, Level::Info);
        let mut f = good();
        f.esps[0].bcd = false;
        assert!(only(&f).text.contains("bcdboot"));
        let mut f = good();
        f.linux[0].efi_mount = false;
        assert_eq!(only(&f).fixes, [Fix::MountEfi { node: "/dev/sda1".into() }]);
    }

    #[test]
    fn efi_partitions_of_this_pc_can_be_opened() {
        // Reads the real drives, and no more than their list.
        for p in facts().unwrap().places.iter().filter(|p| p.esp) {
            assert_eq!(p.fs, "vfat", "{}", p.node);
        }
    }

    #[test]
    fn hidden_partitions_are_no_fault() {
        let mut f = good();
        (f.places[0].seen, f.places[1].seen, f.complete) = (false, false, false);
        let old = std::mem::take(&mut f.esps);
        f.windows.clear();
        assert_eq!(findings(&f), []);
        let all = Facts { esps: old, ..good() };
        merge(&mut f, &all);
        assert!(f.complete && f.esps.len() == 1 && f.windows.len() == 1);
    }

    #[test]
    fn only_what_fits_is_carried_out() {
        let f = good();
        let add =
            |file: &str, name: &str| Fix::AddEntry { node: "/dev/sda1".into(), file: file.into(), name: name.into() };
        assert!(say(&add("efi/ubuntu/shimx64.efi", "ubuntu"), &f).is_ok());
        for bad in [
            add("efi/../../etc/passwd", "x"),
            add("efi/ubuntu/shimx64.efi", "--delete"),
            Fix::RemoveEntry { id: "00FF".into() },
            Fix::Order { ids: vec!["0001".into(), "0001".into()] },
            Fix::Grub { node: "/dev/sda2".into() },
            Fix::MountEfi { node: "/dev/sda3".into() },
            Fix::Fstab { what: "UUID=3550ebdb-root".into() },
            Fix::MenuSettings { shown: true, seconds: 9999, others: true },
        ] {
            assert!(say(&bad, &f).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn systems_are_recognised_by_their_files() {
        let t = Tree::new(
            "linux",
            &[
                ("etc/os-release", "PRETTY_NAME=\"Linux Mint 22\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
                (
                    "etc/fstab",
                    "# old\nUUID=root-1 / ext4 defaults 0 1\nUUID=gone-1 /data ext4 defaults 0 2\nUUID=gone-2 /usb ext4 nofail 0 2\n",
                ),
                ("boot/vmlinuz-6.8", ""),
                ("etc/default/grub", "GRUB_TIMEOUT=0\nGRUB_DISABLE_OS_PROBER=true\n"),
                (
                    "boot/grub/grub.cfg",
                    "set timeout_style=hidden\nmenuentry 'Mint' --class x {\n search --no-floppy --fs-uuid --set=root 11111111-2222\n linux /boot/vmlinuz root=UUID=11111111-2222 ro\n}\n",
                ),
            ],
        );
        let l = linux(&t.0, "/dev/sda1", &[place("/dev/sda1", "ext4", "root-1")]).unwrap();
        assert_eq!((l.name.as_str(), l.id.as_str(), l.kernels), ("Linux Mint 22", "ubuntu", 1));
        assert_eq!(l.lost, [("UUID=gone-1".to_string(), "/data".to_string())]);
        let m = l.menu.unwrap();
        assert_eq!(
            (m.titles, m.starts, m.shown, m.alone),
            (vec!["Mint".to_string()], vec!["11111111-2222".to_string()], false, true)
        );

        let t = Tree::new(
            "windows",
            &[
                ("WINDOWS/system32/ntoskrnl.exe", ""),
                ("Windows2/x", ""),
                ("WINDOWS/system32/Winload.EFI", ""),
                ("hiberfil.sys", "HIBR..."),
            ],
        );
        assert_eq!(windows(&t.0, "n").unwrap(), WindowsAt { node: "n".into(), uefi: true, asleep: true });

        let t = Tree::new(
            "esp",
            &[
                ("EFI/Microsoft/Boot/BCD", ""),
                ("EFI/Microsoft/Boot/bootmgfw.efi", "w"),
                ("EFI/ubuntu/shimx64.efi", "s"),
                ("EFI/ubuntu/grubx64.efi", "g"),
                ("EFI/ubuntu/grub.cfg", "search.fs_uuid 3550ebdb-efd1 root hd0,gpt1\nset prefix=($root)'/boot/grub'\n"),
            ],
        );
        let e = esp(&t.0, "n");
        assert!(e.bcd && e.files.len() == 3);
        assert_eq!(e.grubs, [("efi/ubuntu".to_string(), "3550ebdb-efd1".to_string())]);
        assert_eq!(loaders(&e).iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["Windows Boot Manager", "ubuntu"]);
        fallback(&t.0, "efi/ubuntu/shimx64.efi").unwrap();
        assert_eq!(fs::read_to_string(t.0.join("EFI/BOOT/BOOTX64.EFI")).unwrap(), "s");
        assert!(t.0.join("EFI/BOOT/grubx64.efi").exists());
    }

    #[test]
    fn the_menu_keeps_its_order() {
        let entry = |id: &str, title: &str| {
            format!("menuentry '{title}' --class os $menuentry_id_option '{id}' {{\n\techo {id}\n}}\n")
        };
        let script = |text: &str| format!("#! /bin/sh\ncat << 'END'\n{text}END\n");
        let t = Tree::new(
            "order",
            &[
                (
                    "07_os-prober",
                    &script(&format!(
                        "set timeout_style=menu\n{}",
                        entry("win", "Windows").replace("'Windows'", "\"Windows\"")
                    )),
                ),
                (
                    "10_linux",
                    &script(&format!(
                        "function gfxmode {{\n\tset x=1\n}}\n{}submenu 'More' $menuentry_id_option 'more' {{\n\tmenuentry 'Old' $menuentry_id_option 'old' {{\n\t\ttrue\n\t}}\n}}\n",
                        entry("linux", "Ubuntu")
                    )),
                ),
                (
                    "30_uefi-firmware",
                    &script(
                        "if [ x = x ]; then\n\tmenuentry 'Firmware' $menuentry_id_option 'uefi' {\n\t\tfwsetup\n\t}\nfi\n",
                    ),
                ),
            ],
        );
        let names = ["07_os-prober", "10_linux", "30_uefi-firmware"].map(String::from);
        let ids = ["linux", "script:30_uefi-firmware", "win"].map(String::from);
        arrange(&t.0, &names, Some(&order_script(&names, &ids))).unwrap();
        let go = || {
            let o = std::process::Command::new(t.0.join("06_system-monitor")).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8(o.stdout).unwrap()
        };
        let out = go();
        let now = units(&out);
        // What is not in the list comes last.
        assert_eq!(
            now.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(),
            ["linux", "script:30_uefi-firmware", "win", "more"],
            "{out}"
        );
        assert_eq!((now[1].title.as_str(), now[2].title.as_str()), ("Firmware", "Windows"));
        assert!(out.starts_with("set timeout_style=menu\nfunction gfxmode {") && out.contains("\tmenuentry 'Old'"));
        // A script that fails must stop it, or the menu would lose its systems.
        fs::write(t.0.join("10_linux"), "#!/bin/sh\nexit 3\n").unwrap();
        assert!(!std::process::Command::new(t.0.join("06_system-monitor")).output().unwrap().status.success());
        arrange(&t.0, &names, None).unwrap();
        assert!(!t.0.join("06_system-monitor").exists());
        assert_eq!(std::process::Command::new(t.0.join("10_linux")).status().unwrap().code(), Some(3));

        let mut f = good();
        let m = f.linux[0].menu.as_mut().unwrap();
        m.units = now;
        let order = |ids: &[&str], default: &str| Fix::MenuOrder {
            ids: ids.iter().map(|i| i.to_string()).collect(),
            default: default.into(),
        };
        say(&order(&["win", "linux", "more", "script:30_uefi-firmware"], "win"), &f).unwrap();
        for bad in [
            order(&["win"], "win"),
            order(&["win", "win", "linux", "more", "script:30_uefi-firmware"], "win"),
            order(&["win", "linux", "more", "script:30_uefi-firmware"], "script:30_uefi-firmware"),
            order(&["win", "linux", "more", "script:30_uefi-firmware"], "x"),
            order(&[], ""),
        ] {
            assert!(say(&bad, &f).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn settings_are_changed_in_place() {
        let old = "GRUB_TIMEOUT=0\n#GRUB_DISABLE_OS_PROBER=false\nGRUB_TIMEOUT_STYLE=hidden\n";
        let new = set(&set(old, "GRUB_TIMEOUT", "10"), "GRUB_DISABLE_OS_PROBER", "false");
        assert_eq!(
            new,
            "GRUB_TIMEOUT=10\n#GRUB_DISABLE_OS_PROBER=false\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_DISABLE_OS_PROBER=false\n"
        );
        assert_eq!(
            switch_off("UUID=1 / ext4\nUUID=2 /b ext4\n", "UUID=2"),
            "UUID=1 / ext4\n# switched off by System Monitor: UUID=2 /b ext4\n"
        );
        let t = Tree::new("put", &[("grub", old)]);
        put(&t.0.join("grub"), &new).unwrap();
        assert_eq!(fs::read_to_string(t.0.join("grub")).unwrap(), new);
        assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1);
    }
}
