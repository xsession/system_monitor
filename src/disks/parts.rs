//! Changing partitions: the changes are collected, shown on a copy of the table, and then carried
//! out one by one. A drive is changed by a helper that the system gave the rights; an image of a
//! drive, which is a file, needs none. After each change of a table it is read again and compared.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::stick::{self, How, Mounted, Source, Windows};
use crate::hub::lock;
use crate::model::{Kind, format_value};
use crate::util::{exec, read, read_num, run};

const SHORT: Duration = Duration::from_secs(60);
/// Checking and shrinking a large file system can take hours.
const LONG: Duration = Duration::from_secs(48 * 3600);
const MIB: u64 = 1 << 20;
const CHUNK: usize = 4 << 20;

const LINUX: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const WINDOWS: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
const SWAP: &str = "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F";
const EFI: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
/// Kinds of partition: name, id in a GPT table and in an MBR table.
pub const KINDS: [(&str, &str, &str); 8] = [
    ("Linux file system", LINUX, "83"),
    ("Windows data", WINDOWS, "7"),
    ("EFI system partition", EFI, "ef"),
    ("Swap", SWAP, "82"),
    ("BIOS boot", "21686148-6449-6E6F-744E-656564454649", ""),
    ("Microsoft reserved", "E3C9E316-0B5C-4DB8-817D-F92DF00215AE", ""),
    ("Windows recovery", "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC", "27"),
    ("LVM", "E6D6D379-F507-44C2-A23C-238F2A3DF928", "8e"),
];
/// Marks of a partition in a GPT table: name and bit.
const FLAGS: [(&str, u32); 5] =
    [("required", 0), ("legacy_boot", 2), ("read_only", 60), ("hidden", 62), ("no_letter", 63)];

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Part {
    pub number: u32,
    pub start: u64,
    pub size: u64,
    /// The kind that the table says, as an id.
    pub kind: String,
    pub title: Option<String>,
    pub id: Option<String>,
    pub attrs: u64,
    pub active: bool,
    /// As the tools name it: ext4, ntfs, vfat, swap…
    pub fs: Option<String>,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub mounts: Vec<String>,
    /// Another device lies on it, such as an unlocked volume.
    pub held: bool,
    pub free: Option<u64>,
    /// When that was read, if not now.
    pub read: Option<u64>,
}

impl Part {
    fn end(&self) -> u64 {
        self.start + self.size
    }
    fn extended(&self) -> bool {
        ["5", "f", "85"].contains(&self.kind.as_str())
    }
    fn idle(&self) -> Result<()> {
        if let Some(m) = self.mounts.first() {
            if m == "[SWAP]" {
                bail!("partition {} is in use as swap; switch it off first (sudo swapoff)", self.number);
            }
            let hint = if m == "/" || m.starts_with("/boot") {
                "start the PC from a USB stick to change it"
            } else {
                "unmount it first"
            };
            bail!("partition {} is in use at {m}; {hint}", self.number);
        }
        ensure!(!self.held, "partition {} is in use by an unlocked volume or an array", self.number);
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Table {
    pub path: String,
    pub model: String,
    /// It is a file, not a drive.
    pub file: bool,
    pub read_only: bool,
    pub size: u64,
    pub sector: u64,
    /// "gpt", "dos", or nothing.
    pub kind: Option<String>,
    pub id: Option<String>,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wipe {
    Zero,
    Random,
    /// Tell an SSD that nothing on it is needed.
    Discard,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// A new, empty table.
    Table {
        kind: String,
    },
    /// Without `fs` what lies there is left as it is, which brings back a lost partition.
    Create {
        start: u64,
        size: u64,
        fs: Option<String>,
        label: Option<String>,
        kind: Option<String>,
    },
    Delete {
        part: u32,
    },
    Format {
        part: u32,
        fs: String,
        label: Option<String>,
    },
    /// Move, resize, or both.
    Resize {
        part: u32,
        start: u64,
        size: u64,
    },
    Check {
        part: u32,
        repair: bool,
    },
    Label {
        part: u32,
        label: String,
    },
    NewId {
        part: u32,
    },
    Title {
        part: u32,
        title: String,
    },
    Kind {
        part: u32,
        kind: String,
    },
    Flag {
        part: u32,
        flag: String,
        on: bool,
    },
    /// All of the drive without `part`.
    Wipe {
        part: Option<u32>,
        how: Wipe,
    },
    /// To another kind of table, with the partitions kept.
    Convert {
        kind: String,
    },
    /// A partition of this or another drive into free room.
    Copy {
        from: String,
        from_part: u32,
        start: u64,
        size: u64,
    },
    /// All of another drive onto this one.
    Clone {
        from: String,
    },
    /// A table that was saved before.
    Restore {
        script: String,
    },
    /// Make it a stick that a PC starts from. `sha256` is what the image must have.
    Boot {
        image: String,
        how: How,
        sha256: Option<String>,
        label: Option<String>,
        windows: Windows,
        verify: bool,
    },
    /// Write to all of the drive and read it back, which shows sticks that hold less than they say.
    Probe,
}

fn size_of(v: u64) -> String {
    format_value(Kind::Data, v as f64)
}

// ---------------------------------------------------------------- what is there

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// "sda" for /dev/sda, when it is a whole drive.
fn drive_name(path: &str) -> Option<&str> {
    let name = path.strip_prefix("/dev/")?;
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric());
    let made_up = ["loop", "ram", "zram", "dm", "md", "sr", "nbd"].iter().any(|p| name.starts_with(p));
    (plain && !made_up && Path::new("/sys/block").join(name).exists()).then_some(name)
}

/// The table of a drive or of an image, as it is now.
pub fn look(path: &str) -> Result<Table> {
    ensure!(cfg!(target_os = "linux"), "partitions are only changed on Linux; use Disk Management on Windows");
    match drive_name(path) {
        Some(name) => look_at_drive(name),
        None if path.starts_with("/dev/") && !path.starts_with("/dev/shm/") => bail!("{path} is not a whole drive"),
        None => look_at_file(path),
    }
}

fn look_at_drive(name: &str) -> Result<Table> {
    const COLUMNS: &str =
        "NAME,KNAME,MODEL,FSTYPE,LABEL,UUID,PTTYPE,PTUUID,PARTTYPE,PARTFLAGS,PARTLABEL,PARTUUID,MOUNTPOINTS,FSAVAIL";
    let path = format!("/dev/{name}");
    let dir = Path::new("/sys/block").join(name);
    let all = run("lsblk", &["-J", "-b", "-o", COLUMNS, &path], SHORT)?;
    let all: Value = serde_json::from_str(&all).context("lsblk is too old to list partitions")?;
    let d = &all["blockdevices"][0];
    let num = |p: &Path| read_num(p).map(|v| v as u64);
    let kind = text(&d["pttype"]);
    let mut t = Table {
        model: text(&d["model"]).unwrap_or_else(|| name.into()),
        file: false,
        read_only: read_num(dir.join("ro")) == Some(1.0),
        size: num(&dir.join("size")).context("the drive is gone")? * 512,
        sector: num(&dir.join("queue/logical_block_size")).unwrap_or(512),
        id: text(&d["ptuuid"]),
        parts: Vec::new(),
        kind,
        path,
    };
    // The kernel says which partitions there are. A drive must never look empty because a program
    // left some out, so all of them must be known.
    let listed = d["children"].as_array().cloned().unwrap_or_default();
    for own in std::fs::read_dir(&dir)?.flatten().map(|e| e.path()).filter(|p| p.join("partition").exists()) {
        let node = own.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let c = listed.iter().find(|c| c["kname"] == node.as_str());
        let c = c.with_context(|| format!("lsblk does not tell what {node} is"))?;
        let number = num(&own.join("partition")).context("no number")?;
        let bits = text(&c["partflags"]).and_then(|f| u64::from_str_radix(f.trim_start_matches("0x"), 16).ok());
        let dos = t.kind.as_deref() == Some("dos");
        let held = std::fs::read_dir(own.join("holders")).is_ok_and(|mut h| h.next().is_some());
        let mut mounts: Vec<String> = c["mountpoints"].as_array().into_iter().flatten().filter_map(text).collect();
        mounts.sort();
        let kind = text(&c["parttype"]).unwrap_or_default();
        let kind = if dos { kind.trim_start_matches("0x").into() } else { kind.to_uppercase() };
        t.parts.push(Part {
            number: number as u32,
            start: num(&own.join("start")).context("no start")? * 512,
            size: num(&own.join("size")).context("no size")? * 512,
            kind,
            title: text(&c["partlabel"]),
            id: text(&c["partuuid"]).map(|i| i.to_uppercase()),
            attrs: if dos { 0 } else { bits.unwrap_or(0) },
            active: dos && bits == Some(0x80),
            fs: text(&c["fstype"]),
            label: text(&c["label"]),
            uuid: text(&c["uuid"]),
            mounts,
            held,
            free: c["fsavail"].as_u64().or_else(|| c["fsavail"].as_str()?.parse().ok()),
            read: None,
        });
    }
    ensure!(t.parts.is_empty() || t.kind.is_some(), "the kind of the partition table is unknown");
    if t.kind.is_none() && !d["fstype"].is_null() {
        t.model += " (one file system without a table)";
    }
    // The kernel shows only the head of an extended partition.
    if t.kind.as_deref() == Some("dos") {
        let last = t.parts.iter().filter(|p| p.number > 4).map(Part::end).max();
        if let Some((e, last)) = t.parts.iter_mut().find(|p| p.extended()).zip(last) {
            e.size = e.size.max(last - e.start);
        }
    }
    t.parts.sort_by_key(|p| p.start);
    Ok(t)
}

fn look_at_file(path: &str) -> Result<Table> {
    let about = std::fs::metadata(path).with_context(|| format!("cannot open {path}"))?;
    ensure!(about.is_file(), "{path} is not a file");
    ensure!(Path::new(path).is_absolute(), "give the whole path of the image");
    let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut t =
        Table { path: path.into(), model: name, file: true, size: about.len(), sector: 512, ..Table::default() };
    t.read_only = about.permissions().readonly();
    let listed = exec("sfdisk", &["--json", path], None, SHORT)?;
    if !listed.success {
        // An empty image has no table.
        return Ok(t);
    }
    let v: Value = serde_json::from_str(&listed.stdout).context("sfdisk gave an unexpected answer")?;
    let v = &v["partitiontable"];
    t.kind = text(&v["label"]);
    t.id = text(&v["id"]);
    t.sector = v["sectorsize"].as_u64().unwrap_or(512);
    for p in v["partitions"].as_array().into_iter().flatten() {
        let node = p["node"].as_str().unwrap_or_default();
        let number = node.strip_prefix(path).unwrap_or(node).trim_start_matches('p').parse()?;
        let (start, size) = (p["start"].as_u64().unwrap_or(0) * t.sector, p["size"].as_u64().unwrap_or(0) * t.sector);
        let mut part = Part {
            number,
            start,
            size,
            kind: text(&p["type"]).unwrap_or_default(),
            title: text(&p["name"]),
            id: text(&p["uuid"]),
            attrs: p["attrs"].as_str().map_or(0, bits_of),
            active: p["bootable"].as_bool() == Some(true),
            ..Part::default()
        };
        if !part.extended() {
            let (at, len) = (start.to_string(), size.to_string());
            let told = exec("blkid", &["-p", "-O", &at, "-S", &len, "-o", "export", path], None, SHORT)?.stdout;
            let get =
                |k: &str| told.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.replace('\\', ""));
            (part.fs, part.label, part.uuid) = (get("TYPE"), get("LABEL"), get("UUID"));
            part.free = part
                .fs
                .as_deref()
                .and_then(|fs| super::drive::room(&mut File::open(path).ok()?, fs, start).ok().flatten());
        }
        t.parts.push(part);
    }
    t.parts.sort_by_key(|p| p.start);
    Ok(t)
}

/// "RequiredPartition LegacyBIOSBootable GUID:60,63", as sfdisk writes the marks.
fn bits_of(words: &str) -> u64 {
    let one = |w: &str| match w {
        "RequiredPartition" => 1,
        "NoBlockIOProtocol" => 2,
        "LegacyBIOSBootable" => 4,
        w => w
            .trim_start_matches("GUID:")
            .split(',')
            .filter_map(|n| n.parse::<u32>().ok())
            .filter(|n| *n < 64)
            .fold(0, |b, n| b | 1 << n),
    };
    words.split_whitespace().fold(0, |b, w| b | one(w))
}
fn words_of(bits: u64) -> String {
    let named = [(0, "RequiredPartition"), (1, "NoBlockIOProtocol"), (2, "LegacyBIOSBootable")];
    let mut out: Vec<String> = named.iter().filter(|(b, _)| bits >> b & 1 == 1).map(|(_, n)| n.to_string()).collect();
    let rest: Vec<_> = (48..64).filter(|b| bits >> b & 1 == 1).map(|b| b.to_string()).collect();
    if !rest.is_empty() {
        out.push(format!("GUID:{}", rest.join(",")));
    }
    out.join(" ")
}

impl Table {
    /// Changes when someone else changed the table in the meantime.
    pub fn stamp(&self) -> String {
        let parts = self.parts.iter().map(|p| format!("{}:{}+{} {} {:?}", p.number, p.start, p.size, p.kind, p.uuid));
        format!("{:?} {:?} {} {}", self.kind, self.id, self.size, parts.collect::<Vec<_>>().join(", "))
    }
    fn part(&self, number: u32) -> Result<&Part> {
        self.parts.iter().find(|p| p.number == number).with_context(|| format!("there is no partition {number}"))
    }
    fn part_mut(&mut self, number: u32) -> Result<&mut Part> {
        self.parts.iter_mut().find(|p| p.number == number).with_context(|| format!("there is no partition {number}"))
    }
    fn gpt(&self) -> bool {
        self.kind.as_deref() == Some("gpt")
    }
    /// Where partitions may lie.
    pub fn room(&self) -> (u64, u64) {
        let end =
            if self.gpt() { self.size.saturating_sub(16384 + self.sector) } else { self.size.min(self.sector << 32) };
        (MIB, end / self.sector * self.sector)
    }
    /// Room that no partition has, in order.
    pub fn gaps(&self) -> Vec<(u64, u64)> {
        let (mut at, end) = self.room();
        let mut out = Vec::new();
        for p in self.parts.iter().filter(|p| self.gpt() || p.number <= 4) {
            let from = at.next_multiple_of(MIB);
            if p.start > from && p.start - from >= MIB {
                out.push((from, p.start - from));
            }
            at = at.max(p.end());
        }
        let from = at.next_multiple_of(MIB);
        if end > from && end - from >= MIB {
            out.push((from, end - from));
        }
        out
    }
    fn all_idle(&self) -> Result<()> {
        if let Some(name) = drive_name(&self.path) {
            // Also a file system or a volume that lies on the drive without a table.
            let dir = Path::new("/sys/block").join(name);
            let held = std::fs::read_dir(dir.join("holders")).is_ok_and(|mut h| h.next().is_some());
            ensure!(!held, "the drive is in use by an unlocked volume or an array");
            let mounts = std::fs::read_to_string("/proc/self/mounts")?;
            let on = mounts.lines().filter_map(|l| std::fs::canonicalize(l.split(' ').next()?).ok());
            let own = Path::new(&self.path);
            ensure!(!on.into_iter().any(|p| p == own), "the drive is in use; unmount it first");
        }
        self.parts.iter().try_for_each(Part::idle)
    }
    /// Whether a partition may lie there, apart from the one with this number.
    fn fits(&self, start: u64, size: u64, own: Option<u32>) -> Result<()> {
        ensure!(self.kind.is_some(), "there is no partition table yet; make one first");
        ensure!(
            start.is_multiple_of(self.sector) && size.is_multiple_of(self.sector) && size >= MIB,
            "a partition is at least 1 MiB large"
        );
        let (first, last) = self.room();
        let first = own.and_then(|n| self.part(n).ok()).map_or(first, |p| p.start.min(first));
        let end = start.checked_add(size).context("that is too large")?;
        let over = own.and_then(|n| self.part(n).ok()).map_or(last, |p| p.end().max(last));
        ensure!(
            start >= first && end <= over,
            "that lies outside of the drive's room, {} to {}",
            size_of(first),
            size_of(last)
        );
        for p in self.parts.iter().filter(|p| Some(p.number) != own && (self.gpt() || p.number <= 4)) {
            ensure!(end <= p.start || start >= p.end(), "that overlaps partition {}", p.number);
        }
        Ok(())
    }
    fn next(&self) -> Result<u32> {
        let most = if self.gpt() { 128 } else { 4 };
        let free = (1..=most).find(|n| self.part(*n).is_err());
        free.context(if most == 4 {
            "an MBR table holds four primary partitions; convert it to GPT for more"
        } else {
            "the table is full"
        })
    }
}

// ---------------------------------------------------------------- the file systems

struct Tool {
    fs: &'static str,
    make: &'static str,
    most: usize,
}
/// What can be made here, with the length of its label.
const MAKERS: [Tool; 11] = [
    Tool { fs: "ext4", make: "mkfs.ext4", most: 16 },
    Tool { fs: "ext3", make: "mkfs.ext3", most: 16 },
    Tool { fs: "ext2", make: "mkfs.ext2", most: 16 },
    Tool { fs: "ntfs", make: "mkfs.ntfs", most: 32 },
    Tool { fs: "fat32", make: "mkfs.vfat", most: 11 },
    Tool { fs: "fat16", make: "mkfs.vfat", most: 11 },
    Tool { fs: "exfat", make: "mkfs.exfat", most: 11 },
    Tool { fs: "btrfs", make: "mkfs.btrfs", most: 255 },
    Tool { fs: "xfs", make: "mkfs.xfs", most: 12 },
    Tool { fs: "f2fs", make: "mkfs.f2fs", most: 255 },
    Tool { fs: "swap", make: "mkswap", most: 15 },
];

/// The programs of the system for file systems are not in everyone's search path.
fn tool(name: &str) -> Option<PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}
/// File systems that this PC can make, and those that need another package.
pub fn makers() -> (Vec<&'static str>, Vec<&'static str>) {
    let (yes, no): (Vec<&Tool>, _) = MAKERS.iter().partition(|m| tool(m.make).is_some());
    (yes.iter().map(|m| m.fs).collect(), no.iter().map(|m| m.fs).collect())
}
fn maker(fs: &str) -> Result<&'static Tool> {
    let m = MAKERS.iter().find(|m| m.fs == fs).with_context(|| format!("{fs} cannot be made here"))?;
    ensure!(tool(m.make).is_some(), "{} is not installed, which makes {fs}", m.make);
    Ok(m)
}
fn good_label(fs: &str, label: &str) -> Result<()> {
    let family = if fs == "vfat" { "fat32" } else { fs };
    let most = MAKERS.iter().find(|m| m.fs == family).map_or(0, |m| m.most);
    ensure!(most > 0, "the label of {fs} cannot be changed here");
    ensure!(!label.starts_with('-') && !label.chars().any(char::is_control), "that label cannot be used");
    ensure!(label.len() <= most, "a label of {fs} has at most {most} characters");
    let fat = family.starts_with("fat") || family == "exfat";
    ensure!(
        !fat || label.is_ascii()
            && !label.contains(['*', '?', '.', ',', ';', ':', '/', '\\', '|', '+', '=', '<', '>', '[', ']', '"']),
        "that label cannot be used on {fs}"
    );
    Ok(())
}
fn kind_for(gpt: bool, fs: Option<&str>) -> &'static str {
    let windows = |f: &str| ["ntfs", "exfat"].contains(&f);
    match (gpt, fs) {
        (true, Some("swap")) => SWAP,
        (false, Some("swap")) => "82",
        (true, Some(f)) if windows(f) || f.starts_with("fat") => WINDOWS,
        (false, Some(f)) if f.starts_with("fat") => "c",
        (false, Some(f)) if windows(f) => "7",
        (true, _) => LINUX,
        (false, _) => "83",
    }
}
/// How the tools name a file system after it was made.
fn shown(fs: &str) -> String {
    if fs.starts_with("fat") { "vfat".into() } else { fs.into() }
}

#[derive(PartialEq)]
enum Family {
    Ext,
    Ntfs,
    Fat,
    Swap,
    Other,
}
fn family(p: &Part) -> Family {
    match p.fs.as_deref().unwrap_or("") {
        "ext2" | "ext3" | "ext4" => Family::Ext,
        "ntfs" => Family::Ntfs,
        "vfat" => Family::Fat,
        "swap" => Family::Swap,
        _ => Family::Other,
    }
}

// ---------------------------------------------------------------- on a copy of the table

/// What a change does, in a sentence. The table becomes what it will be; nothing else is touched.
pub fn plan(t: &mut Table, op: &Op) -> Result<String> {
    ensure!(!t.read_only, "it is write-protected");
    let table_kind = |k: &str| ["gpt", "dos"].contains(&k);
    let named = |k: &str| if k == "gpt" { "GPT" } else { "MBR" };
    match op {
        Op::Table { kind } => {
            ensure!(table_kind(kind), "a table is GPT or MBR");
            t.all_idle()?;
            t.kind = Some(kind.clone());
            t.id = None;
            let lost = std::mem::take(&mut t.parts).len();
            Ok(format!("Make a new, empty {} table. The {lost} partitions on it are lost", named(kind)))
        }
        Op::Create { start, size, fs, label, kind } => {
            t.fits(*start, *size, None)?;
            let number = t.next()?;
            if let Some(f) = fs {
                maker(f)?;
                good_label(f, label.as_deref().unwrap_or(""))?;
            }
            let kind = kind.clone().unwrap_or_else(|| kind_for(t.gpt(), fs.as_deref()).into());
            good_kind(t, &kind)?;
            t.parts.push(Part {
                number,
                start: *start,
                size: *size,
                kind,
                fs: fs.as_deref().map(shown),
                label: label.clone().filter(|l| !l.is_empty()),
                ..Part::default()
            });
            t.parts.sort_by_key(|p| p.start);
            let what = fs.as_deref().map_or("without touching what lies there".into(), |f| format!("with {f}"));
            Ok(format!("Make partition {number}, {} at {}, {what}", size_of(*size), size_of(*start)))
        }
        Op::Delete { part } => {
            let p = t.part(*part)?;
            p.idle()?;
            ensure!(
                !p.extended() || !t.parts.iter().any(|p| p.number > 4),
                "delete the logical partitions inside of it first"
            );
            let said = format!("Delete partition {part}{}, {}. What is on it is lost", about(p), size_of(p.size));
            t.parts.retain(|p| p.number != *part);
            if !t.gpt() && *part > 4 {
                // Logical partitions are always counted without a gap.
                t.parts.iter_mut().filter(|p| p.number > *part).for_each(|p| p.number -= 1);
            }
            Ok(said)
        }
        Op::Format { part, fs, label } => {
            maker(fs)?;
            good_label(fs, label.as_deref().unwrap_or(""))?;
            let gpt = t.gpt();
            let p = t.part_mut(*part)?;
            p.idle()?;
            ensure!(!p.extended(), "an extended partition holds others, not files");
            let said = format!("Format partition {part}{} with {fs}. What is on it is lost", about(p));
            if p.kind != EFI && p.kind != "ef" {
                p.kind = kind_for(gpt, Some(fs)).into();
            }
            (p.fs, p.label, p.uuid) = (Some(shown(fs)), label.clone().filter(|l| !l.is_empty()), None);
            Ok(said)
        }
        Op::Resize { part, start, size } => {
            t.fits(*start, *size, Some(*part))?;
            let p = t.part(*part)?.clone();
            ensure!(*start != p.start || *size != p.size, "partition {part} already lies there");
            ensure!(
                t.gpt() || (*part <= 4 && !p.extended()),
                "logical partitions of an MBR table are not moved or resized here; convert the table to GPT first"
            );
            let sized = matches!(family(&p), Family::Ext | Family::Ntfs | Family::Swap) || p.fs.is_none();
            ensure!(
                *size == p.size || sized,
                "{} can be moved and copied here, but not resized",
                p.fs.as_deref().unwrap_or("it")
            );
            // Linux can make room at the end of ext4 while it is in use.
            let live = family(&p) == Family::Ext && *start == p.start && *size > p.size && !p.held;
            if !live {
                p.idle()?;
            }
            let mut said = Vec::new();
            if *start != p.start {
                said.push(format!("move it from {} to {}", size_of(p.start), size_of(*start)));
            }
            if *size != p.size {
                let way = if *size > p.size { "grow" } else { "shrink" };
                said.push(format!("{way} it from {} to {}", size_of(p.size), size_of(*size)));
            }
            let own = t.part_mut(*part)?;
            // What is in use stays, so the free room takes the difference.
            own.free = own.free.and_then(|f| (f + *size).checked_sub(own.size));
            (own.start, own.size) = (*start, *size);
            t.parts.sort_by_key(|p| p.start);
            Ok(format!("Partition {part}{}: {}", about(&p), said.join(" and ")))
        }
        Op::Check { part, repair } => {
            let p = t.part(*part)?;
            ensure!(
                matches!(family(p), Family::Ext | Family::Ntfs | Family::Fat),
                "{} cannot be checked here",
                p.fs.as_deref().unwrap_or("it")
            );
            p.idle()?;
            Ok(format!(
                "Check partition {part}{}{}",
                about(p),
                if *repair { " and repair what is wrong" } else { ", without changing it" }
            ))
        }
        Op::Label { part, label } => {
            let p = t.part_mut(*part)?;
            good_label(p.fs.as_deref().context("there is no file system to name")?, label)?;
            ensure!(
                family(p) != Family::Other,
                "the label of {} cannot be changed here",
                p.fs.as_deref().unwrap_or("it")
            );
            p.idle()?;
            let said = format!("Label partition {part}{} “{label}”", about(p));
            p.label = Some(label.clone()).filter(|l| !l.is_empty());
            Ok(said)
        }
        Op::NewId { part } => {
            let p = t.part_mut(*part)?;
            ensure!(family(p) != Family::Other, "the id of {} cannot be changed here", p.fs.as_deref().unwrap_or("it"));
            p.idle()?;
            p.uuid = None;
            Ok(format!(
                "Give the file system of partition {part} a new id. What names the old one, such as /etc/fstab, must be changed"
            ))
        }
        Op::Title { part, title } => {
            ensure!(t.gpt(), "only a GPT table has names");
            ensure!(
                title.encode_utf16().count() <= 36
                    && !title.chars().any(|c| c.is_control() || c == '"')
                    && !title.starts_with('-'),
                "that name cannot be used"
            );
            t.part_mut(*part)?.title = Some(title.clone()).filter(|l| !l.is_empty());
            Ok(format!("Name partition {part} “{title}” in the table"))
        }
        Op::Kind { part, kind } => {
            good_kind(t, kind)?;
            let p = t.part_mut(*part)?;
            ensure!(!p.extended(), "an extended partition stays one");
            p.kind = kind.clone();
            let name = KINDS.iter().find(|(_, g, d)| g == kind || d == kind).map_or(kind.as_str(), |(n, ..)| n);
            Ok(format!("Mark partition {part} as {name}"))
        }
        Op::Flag { part, flag, on } => {
            let gpt = t.gpt();
            let way = if *on { "Set" } else { "Clear" };
            let said = format!("{way} the mark “{}” of partition {part}", flag.replace('_', " "));
            if flag == "active" {
                ensure!(!gpt && *part <= 4, "only primary partitions of an MBR table can be the active one");
                t.part(*part)?;
                t.parts.iter_mut().for_each(|p| p.active = p.number == *part && *on);
                return Ok(said);
            }
            ensure!(gpt, "only a GPT table has this mark");
            let (_, bit) = FLAGS.iter().find(|(n, _)| n == flag).with_context(|| format!("there is no mark {flag}"))?;
            let p = t.part_mut(*part)?;
            p.attrs = if *on { p.attrs | 1 << bit } else { p.attrs & !(1 << bit) };
            Ok(said)
        }
        Op::Wipe { part, how } => {
            ensure!(*how != Wipe::Discard || !t.file, "a file cannot be discarded; use zeros");
            let how = match how {
                Wipe::Zero => "zeros",
                Wipe::Random => "random data",
                Wipe::Discard => "the drive's own discarding",
            };
            let Some(n) = part else {
                t.all_idle()?;
                t.parts.clear();
                (t.kind, t.id) = (None, None);
                return Ok(format!(
                    "Erase all of the drive with {how}, {}. Nothing can be brought back",
                    size_of(t.size)
                ));
            };
            let p = t.part_mut(*n)?;
            p.idle()?;
            ensure!(!p.extended(), "an extended partition holds others; erase them one by one");
            let said = format!("Erase partition {n}{} with {how}. Nothing on it can be brought back", about(p));
            (p.fs, p.label, p.uuid) = (None, None, None);
            Ok(said)
        }
        Op::Convert { kind } => {
            ensure!(table_kind(kind), "a table is GPT or MBR");
            ensure!(t.kind.is_some() && t.kind.as_deref() != Some(kind.as_str()), "it already has that kind of table");
            ensure!(tool("sgdisk").is_some(), "sgdisk is not installed (package gdisk)");
            t.all_idle()?;
            let gpt = kind == "gpt";
            if gpt {
                let last = t.parts.iter().map(Part::end).max().unwrap_or(0);
                ensure!(
                    t.size - last >= 34 * t.sector,
                    "a GPT table needs a little room at the end; shrink the last partition by 1 MiB first"
                );
                t.parts.retain(|p| !p.extended());
            } else {
                ensure!(
                    t.parts.len() <= 4,
                    "an MBR table holds only four primary partitions, here are {}",
                    t.parts.len()
                );
                ensure!(t.parts.iter().all(|p| p.end() <= t.sector << 32), "an MBR table reaches only 2 TiB far");
            }
            for p in &mut t.parts {
                p.kind = converted(&p.kind, gpt).into();
                (p.title, p.id, p.attrs, p.active) = (None, None, 0, false);
            }
            if !gpt {
                t.parts.iter_mut().zip(1..).for_each(|(p, n)| p.number = n);
            }
            (t.kind, t.id) = (Some(kind.clone()), None);
            Ok(format!(
                "Change the table to {}, with all partitions kept. An installed system may not start afterwards until its loader is set up again",
                named(kind)
            ))
        }
        Op::Copy { from, from_part, start, size } => {
            let source = if *from == t.path { t.clone() } else { look(from)? };
            let p = source.part(*from_part)?;
            p.idle()?;
            ensure!(!p.extended(), "an extended partition cannot be copied");
            t.fits(*start, *size, None)?;
            ensure!(
                *size == p.size || (*size > p.size && family(p) != Family::Other && family(p) != Family::Fat),
                "the copy needs the same size as partition {from_part}, {}",
                size_of(p.size)
            );
            let number = t.next()?;
            let kind = if t.gpt() == source.gpt() { p.kind.clone() } else { converted(&p.kind, t.gpt()).into() };
            t.parts.push(Part {
                number,
                start: *start,
                size: *size,
                kind,
                id: None,
                uuid: None,
                mounts: Vec::new(),
                ..p.clone()
            });
            t.parts.sort_by_key(|p| p.start);
            Ok(format!("Copy partition {from_part} of {from}{}, {}, as partition {number}", about(p), size_of(p.size)))
        }
        Op::Clone { from } => {
            ensure!(*from != t.path, "that is the same drive");
            t.all_idle()?;
            let source = look(from)?;
            source.all_idle().context(
                "a drive in use cannot be copied whole, since it changes meanwhile. Start the PC from a USB stick",
            )?;
            ensure!(source.kind.is_some(), "{from} has no partition table");
            ensure!(source.sector == t.sector, "the drives have sectors of different sizes");
            let need = source.parts.iter().map(Part::end).max().unwrap_or(0) + MIB;
            ensure!(
                t.size >= need,
                "it is too small: {} are needed. Shrink the last partition of the other drive first",
                size_of(need)
            );
            (t.kind, t.id, t.parts) = (source.kind, None, source.parts);
            Ok(format!(
                "Copy all of {} ({}) onto this drive. What is on this drive is lost. The copy has the same ids, so do not leave both connected",
                from, source.model
            ))
        }
        Op::Boot { image, how, sha256, label, windows, .. } => {
            stick_only(t)?;
            let i = stick::inspect(image)?;
            ensure!(*image != t.path, "that is the same image");
            let how = i.how(*how)?;
            ensure!(
                sha256.as_ref().is_none_or(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())),
                "a SHA-256 checksum has 64 letters and digits"
            );
            if let Some(l) = label {
                good_label("fat32", l)?;
            }
            // Of a packed image the size is only known while it is written.
            let need = i.size + if how == How::Files { i.size / 40 + 200 * MIB } else { 0 };
            ensure!(t.size >= need, "the stick is too small: {} are needed", size_of(need));
            (t.kind, t.id, t.parts) = (None, None, Vec::new());
            let name = Path::new(image).file_name().unwrap_or_default().to_string_lossy().into_owned();
            let way = if how == How::Files { "the files of" } else { "all of" };
            let told = if *windows == Windows::default() || how != How::Files {
                ""
            } else {
                ", with answers for the setup of Windows"
            };
            Ok(format!("Put {way} {name} ({}) on it, to start a PC from{told}. What is on it is lost", size_of(i.size)))
        }
        Op::Probe => {
            stick_only(t)?;
            (t.kind, t.id, t.parts) = (None, None, Vec::new());
            Ok(format!("Write to all {} and read them back. What is on it is lost", size_of(t.size)))
        }
        Op::Restore { script } => {
            t.all_idle()?;
            (t.kind, t.parts) = scripted(script, t.sector)?;
            let last = t.parts.iter().map(Part::end).max().unwrap_or(0);
            ensure!(last <= t.size, "that table belongs to a larger drive");
            Ok(format!("Put a saved table with {} partitions back. The contents are not touched", t.parts.len()))
        }
    }
}

/// Whole drives are only filled when they are sticks or cards, or images of one.
fn stick_only(t: &Table) -> Result<()> {
    t.all_idle()?;
    ensure!(t.file || drive_name(&t.path).is_some_and(stick::is_stick), "this is no USB stick or memory card");
    Ok(())
}

fn about(p: &Part) -> String {
    match (&p.label, &p.fs) {
        (Some(l), Some(f)) => format!(" “{l}” ({f})"),
        (None, Some(f)) => format!(" ({f})"),
        _ => String::new(),
    }
}
fn good_kind(t: &Table, kind: &str) -> Result<()> {
    let hex = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
    let good = if t.gpt() {
        kind.len() == 36 && kind.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && kind.split('-').all(hex)
    } else {
        kind.len() <= 2 && hex(kind) && !["0", "00", "5", "f", "85"].contains(&kind)
    };
    ensure!(good, "“{kind}” is no kind of partition of this table");
    Ok(())
}
fn converted(kind: &str, gpt: bool) -> &'static str {
    let row = KINDS.iter().find(|(_, g, d)| if gpt { *d == kind } else { g.eq_ignore_ascii_case(kind) });
    match (row, gpt) {
        (Some((_, g, _)), true) => g,
        (Some((_, _, d)), false) if !d.is_empty() => d,
        (_, true) if ["b", "c", "e", "6"].contains(&kind) => WINDOWS,
        (_, true) => LINUX,
        (_, false) => "83",
    }
}

/// The table in a script of sfdisk, as it is saved before every change.
fn scripted(script: &str, sector: u64) -> Result<(Option<String>, Vec<Part>)> {
    ensure!(script.len() < 100_000, "that is no saved table");
    let kind = script.lines().find_map(|l| l.strip_prefix("label:")).map(|k| k.trim().to_string());
    ensure!(kind.as_deref().is_some_and(|k| k == "gpt" || k == "dos"), "that is no saved table");
    let mut parts = Vec::new();
    for l in script.lines().filter(|l| l.contains("start=")) {
        let (node, rest) = l.split_once(" : ").context("that is no saved table")?;
        let field = |k: &str| {
            rest.split(',').find_map(|f| {
                f.trim().strip_prefix(k)?.strip_prefix('=').map(|v| v.trim().trim_matches('"').to_string())
            })
        };
        let digits = node.trim().rsplit(|c: char| !c.is_ascii_digit()).next().unwrap_or("");
        let number =
            |k: &str| field(k).and_then(|v| v.parse::<u64>().ok()).with_context(|| format!("a partition has no {k}"));
        parts.push(Part {
            number: digits.parse().context("a partition has no number")?,
            start: number("start")? * sector,
            size: number("size")? * sector,
            kind: field("type").unwrap_or_default(),
            title: field("name"),
            id: field("uuid"),
            attrs: field("attrs").as_deref().map_or(0, bits_of),
            active: rest.contains("bootable"),
            ..Part::default()
        });
    }
    Ok((kind, parts))
}

#[derive(Debug, Default, Serialize)]
pub struct Preview {
    pub steps: Vec<String>,
    /// The table after all changes that are possible.
    pub after: Table,
    pub gaps: Vec<(u64, u64)>,
    pub room: (u64, u64),
    /// Why the last change is not possible.
    pub problem: Option<String>,
    /// What the changes are based on, to be sent back with them.
    pub stamp: String,
}

pub fn preview(path: &str, ops: &[Op]) -> Result<Preview> {
    let mut t = look(path)?;
    let mut out = Preview { stamp: t.stamp(), ..Preview::default() };
    for op in ops {
        let before = t.clone();
        match plan(&mut t, op) {
            Ok(s) => out.steps.push(s),
            Err(e) => {
                out.problem = Some(format!("{e:#}"));
                t = before;
                break;
            }
        }
    }
    (out.gaps, out.room) = (t.gaps(), t.room());
    out.after = t;
    Ok(out)
}

// ---------------------------------------------------------------- carrying it out

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Running,
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub path: String,
    pub state: State,
    pub steps: Vec<String>,
    /// Number of the step that runs, from 0.
    pub step: usize,
    /// Bytes, while something is copied or erased.
    pub done: u64,
    pub total: u64,
    pub log: Vec<String>,
    pub problem: Option<String>,
    /// The table as it was, in the words of sfdisk.
    pub saved: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Work {
    pub path: String,
    /// What the changes were planned on.
    pub stamp: String,
    pub ops: Vec<Op>,
}

struct Doer<'a> {
    t: Table,
    p: Progress,
    tell: &'a mut dyn FnMut(&Progress),
    told: Instant,
    /// NTFS wants a check by Windows after it was resized here, and then takes changes only when forced.
    resized: Vec<u32>,
}

/// Carry out all changes. `stop` is asked between them only, since half a move would lose data.
pub fn carry_out(work: &Work, stop: &AtomicBool, tell: &mut dyn FnMut(&Progress)) -> Progress {
    let p = Progress { path: work.path.clone(), ..Progress::default() };
    let mut d = Doer { t: Table::default(), p, tell, told: Instant::now(), resized: Vec::new() };
    let ended = d.all(work, stop);
    d.p.state = match &ended {
        Ok(state) => *state,
        Err(_) => State::Failed,
    };
    d.p.problem = ended.err().map(|e| format!("{e:#}"));
    (d.tell)(&d.p);
    d.p
}

impl Doer<'_> {
    fn all(&mut self, work: &Work, stop: &AtomicBool) -> Result<State> {
        self.t = look(&work.path)?;
        ensure!(
            self.t.stamp() == work.stamp,
            "the drive was changed in the meantime. Look at it again, then plan anew"
        );
        // All of it must be possible before the first change.
        let mut t = self.t.clone();
        for op in &work.ops {
            self.p.steps.push(plan(&mut t, op)?);
        }
        if self.t.kind.is_some() {
            self.p.saved = Some(run("sfdisk", &["--dump", &self.t.path], SHORT)?);
        }
        for (i, op) in work.ops.iter().enumerate() {
            if stop.load(Relaxed) {
                return Ok(State::Stopped);
            }
            (self.p.step, self.p.done, self.p.total) = (i, 0, 0);
            let mut want = self.t.clone();
            plan(&mut want, op)?;
            (self.tell)(&self.p);
            self.one(op, &want).with_context(|| format!("step {} failed", i + 1))?;
            self.settle();
            let is = look(&self.t.path)?;
            // What an image brings along is only known now.
            if !matches!(op, Op::Boot { .. }) {
                same(&is, &want)?;
            }
            self.t = is;
        }
        self.p.step = work.ops.len();
        Ok(State::Done)
    }

    fn say(&mut self, text: &str) {
        for l in text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()) {
            // Some tools draw a progress bar with these.
            let l = l.rsplit('\r').next().unwrap_or(l);
            self.p.log.push(l.chars().take(300).collect());
        }
        let over = self.p.log.len().saturating_sub(400);
        self.p.log.drain(..over);
        (self.tell)(&self.p);
    }

    /// Run a program; all but the exit codes in `fine` are failures.
    fn tool(&mut self, name: &str, args: &[&str], input: Option<&str>, fine: &[i32]) -> Result<()> {
        let program = tool(name).with_context(|| format!("{name} is not installed"))?;
        self.say(&format!("$ {name} {}", args.join(" ")));
        let mut command = Command::new(program);
        command.args(args).env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn()?;
        if let Some(mut to) = child.stdin.take() {
            let _ = to.write_all(input.unwrap_or("").as_bytes());
        }
        let started = Instant::now();
        let errors = child.stderr.take().map(|mut e| {
            std::thread::spawn(move || {
                let mut s = Vec::new();
                let _ = e.read_to_end(&mut s);
                String::from_utf8_lossy(&s).into_owned()
            })
        });
        let mut said = Vec::new();
        child.stdout.take().context("no output")?.read_to_end(&mut said)?;
        self.say(&String::from_utf8_lossy(&said));
        let errors = errors.and_then(|e| e.join().ok()).unwrap_or_default();
        self.say(&errors);
        let status = child.wait()?;
        ensure!(started.elapsed() < LONG, "{name} took too long");
        let code = status.code().unwrap_or(-1);
        if code != 0 && !fine.contains(&code) {
            let last = errors.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            bail!("{name} ended with {code}{}{last}", if last.is_empty() { "" } else { ": " });
        }
        Ok(())
    }

    /// Change the table with sfdisk, without it touching the contents.
    fn table(&mut self, args: &[&str], input: Option<&str>) -> Result<()> {
        let path = self.t.path.clone();
        let mut all = vec!["--no-reread", "--force", "--wipe", "never", "--wipe-partitions", "never", "--quiet"];
        all.extend(args.iter().map(|a| if *a == "@" { path.as_str() } else { a }));
        self.tool("sfdisk", &all, input, &[])?;
        self.settle();
        Ok(())
    }

    /// Have the kernel take over the table, and forget what it kept of the old one.
    fn settle(&mut self) {
        if self.t.file {
            return;
        }
        let path = self.t.path.clone();
        let _ = exec("sync", &[], None, LONG);
        let _ = exec("blockdev", &["--flushbufs", &path], None, SHORT);
        // Without partitions there is nothing to compare, so drop them all.
        if exec("blockdev", &["--rereadpt", &path], None, SHORT).map(|d| !d.success).unwrap_or(true) {
            let _ = exec("partx", &["--update", &path], None, SHORT);
        }
        let _ = exec("udevadm", &["trigger", "--settle", "--subsystem-match=block"], None, SHORT);
        let _ = exec("udevadm", &["settle"], None, SHORT);
    }

    /// Give a tool the partition: its device, or a copy of that part of the image.
    fn on(&mut self, p: &Part, change: bool, work: &mut dyn FnMut(&mut Self, &str) -> Result<()>) -> Result<()> {
        if !self.t.file {
            let node = self.device(p.number)?;
            work(self, &node)?;
            let _ = exec("blockdev", &["--flushbufs", &node], None, SHORT);
            return Ok(());
        }
        let copy = Copy(PathBuf::from(format!("{}.part{}-{}", self.t.path, p.number, std::process::id())));
        let node = copy.0.to_string_lossy().into_owned();
        OpenOptions::new().write(true).create_new(true).open(&copy.0)?.set_len(p.size)?;
        let image = self.t.path.clone();
        self.copy(&image, p.start, &node, 0, p.size)?;
        work(self, &node)?;
        if change {
            // A smaller file system leaves a shorter file.
            OpenOptions::new().write(true).open(&copy.0)?.set_len(p.size)?;
            self.copy(&node, 0, &image, p.start, p.size)?;
        }
        Ok(())
    }

    /// Copy bytes, also onto a place that overlaps the first one.
    fn copy(&mut self, from: &str, at: u64, to: &str, onto: u64, size: u64) -> Result<()> {
        let same = from == to;
        if same && at == onto {
            return Ok(());
        }
        let mut source = File::open(from).with_context(|| format!("cannot read {from}"))?;
        let mut target = OpenOptions::new().write(true).open(to).with_context(|| format!("cannot write {to}"))?;
        let mut old = if self.t.file { Some(File::open(to)?) } else { None };
        // From the end when it moves to the right, so that nothing is written over before it is read.
        let backwards = same && onto > at;
        let (mut buffer, mut there) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
        (self.p.done, self.p.total) = (0, size);
        while self.p.done < size {
            let n = (size - self.p.done).min(CHUNK as u64);
            let place = if backwards { size - self.p.done - n } else { self.p.done };
            let part = &mut buffer[..n as usize];
            source.seek(SeekFrom::Start(at + place))?;
            source.read_exact(part).with_context(|| format!("cannot read at {}", at + place))?;
            // An image stays small where nothing is written.
            let equal = match &mut old {
                Some(o) => {
                    let there = &mut there[..n as usize];
                    o.seek(SeekFrom::Start(onto + place))?;
                    o.read_exact(there).is_ok() && *there == *part
                }
                None => false,
            };
            if !equal {
                target.seek(SeekFrom::Start(onto + place))?;
                target.write_all(part).with_context(|| format!("cannot write at {}", onto + place))?;
            }
            self.p.done += n;
            self.pace();
        }
        target.sync_all()?;
        Ok(())
    }
    fn pace(&mut self) {
        if self.told.elapsed() > Duration::from_millis(400) {
            self.told = Instant::now();
            (self.tell)(&self.p);
        }
    }

    fn one(&mut self, op: &Op, want: &Table) -> Result<()> {
        let path = self.t.path.clone();
        let sector = self.t.sector;
        match op {
            Op::Table { kind } => self.table(&["@"], Some(&format!("label: {kind}\n"))),
            Op::Create { start, size, fs, label, .. } => {
                let new = added(&self.t, want)?;
                self.add(&new, *start, *size, sector)?;
                match fs {
                    Some(f) => self.on(&new, true, &mut |d, node| d.make(node, f, label.as_deref(), start / sector)),
                    None => Ok(()),
                }
            }
            Op::Delete { part } => self.table(&["--delete", "@", &part.to_string()], None),
            Op::Format { part, fs, label } => {
                let p = self.t.part(*part)?.clone();
                self.on(&p, true, &mut |d, node| d.make(node, fs, label.as_deref(), p.start / sector))?;
                self.kind(*part, &p.kind, &want.part(*part)?.kind)
            }
            Op::Resize { part, start, size } => self.resize(*part, *start, *size),
            Op::Check { part, repair } => {
                let p = self.t.part(*part)?.clone();
                self.on(&p, *repair, &mut |d, node| d.check(&p, node, *repair))
            }
            Op::Label { part, label } => {
                let p = self.t.part(*part)?.clone();
                self.on(&p, true, &mut |d, node| match family(&p) {
                    Family::Ext => d.tool("tune2fs", &["-L", label, node], None, &[]),
                    Family::Ntfs if d.resized.contains(part) => d.tool("ntfslabel", &["-f", node, label], None, &[]),
                    Family::Ntfs => d.tool("ntfslabel", &[node, label], None, &[]),
                    Family::Swap => d.tool("swaplabel", &["-L", label, node], None, &[]),
                    Family::Fat if label.is_empty() => d.tool("fatlabel", &["-r", node], None, &[]),
                    Family::Fat => d.tool("fatlabel", &[node, &label.to_uppercase()], None, &[]),
                    Family::Other => bail!("its label cannot be changed"),
                })
            }
            Op::NewId { part } => {
                let p = self.t.part(*part)?.clone();
                self.on(&p, true, &mut |d, node| d.new_id(&p, node))
            }
            Op::Title { part, title } => self.table(&["--part-label", "@", &part.to_string(), title], None),
            Op::Kind { part, kind } => {
                let now = self.t.part(*part)?.kind.clone();
                self.kind(*part, &now, kind)
            }
            Op::Flag { part, flag, on } if flag == "active" => {
                let n = part.to_string();
                self.table(&["--activate", "@", if *on { &n } else { "-" }], None)
            }
            Op::Flag { part, .. } => {
                let words = words_of(want.part(*part)?.attrs);
                self.table(&["--part-attrs", "@", &part.to_string(), &words], None)
            }
            Op::Wipe { part, how } => {
                let (at, size) = match part {
                    Some(n) => self.t.part(*n).map(|p| (p.start, p.size))?,
                    None => (0, self.t.size),
                };
                self.erase(&path, at, size, *how)
            }
            Op::Convert { kind } if kind == "gpt" => self.tool("sgdisk", &["--mbrtogpt", &path], None, &[]),
            Op::Convert { .. } => {
                // sgdisk takes the first sectors of the parts in this order.
                let all = self.t.parts.iter().map(|p| p.number.to_string()).collect::<Vec<_>>().join(":");
                self.tool("sgdisk", &[&format!("--gpttombr={all}"), &path], None, &[])?;
                let kinds: Vec<_> = want.parts.iter().map(|p| (p.number, p.kind.clone())).collect();
                kinds.iter().try_for_each(|(n, k)| self.table(&["--part-type", "@", &n.to_string(), k], None))
            }
            Op::Copy { from, from_part, start, size } => {
                let source = if *from == path { self.t.clone() } else { look(from)? };
                let p = source.part(*from_part)?.clone();
                let new = added(&self.t, want)?;
                self.add(&new, *start, *size, sector)?;
                self.copy(from, p.start, &path, *start, p.size)?;
                self.hidden(&p, *start)?;
                self.settle();
                self.on(&new, true, &mut |d, node| {
                    d.new_id(&p, node)?;
                    if *size > p.size { d.fit(&p, node, *size, false) } else { Ok(()) }
                })
            }
            Op::Clone { from } => {
                let source = look(from)?;
                let size = source.parts.iter().map(Part::end).max().unwrap_or(0).max(MIB);
                // An old table at the end would contradict the new one.
                self.erase(&path, 0, MIB, Wipe::Zero)?;
                self.erase(&path, self.t.size - MIB, MIB, Wipe::Zero)?;
                self.copy(from, 0, &path, 0, size)?;
                if source.gpt() { self.tool("sgdisk", &["--move-second-header", &path], None, &[]) } else { Ok(()) }
            }
            Op::Restore { script } => self.table(&["@"], Some(script)),
            Op::Probe => self.probe(),
            Op::Boot { image, how, sha256, label, windows, verify } => {
                if stick::root() {
                    stick::may_read(image)?;
                }
                let i = stick::inspect(image)?;
                if let Some(want) = sha256 {
                    self.say("The checksum is worked out. That can take minutes.");
                    let is = exec("sha256sum", &["--", image], None, LONG)?;
                    let is = is.stdout.trim_start_matches('\\').split(' ').next().unwrap_or("").to_string();
                    ensure!(is.eq_ignore_ascii_case(want), "the image is damaged or another one: its checksum is {is}");
                    self.say("The checksum is right.");
                }
                // What was there must not shine through at either end.
                self.erase(&path, 0, MIB, Wipe::Zero)?;
                self.erase(&path, self.t.size - MIB, MIB, Wipe::Zero)?;
                match i.how(*how)? {
                    How::Files => self.disc(&i, label.as_deref(), windows, *verify),
                    _ => self.image(&i, *verify),
                }
            }
        }
    }

    fn add(&mut self, new: &Part, start: u64, size: u64, sector: u64) -> Result<()> {
        let mut line = format!("start={}, size={}, type={}", start / sector, size / sector, new.kind);
        if let Some(t) = new.title.as_ref().filter(|t| self.t.gpt() && !t.contains('"')) {
            line += &format!(", name=\"{t}\"");
        }
        if new.attrs != 0 {
            line += &format!(", attrs=\"{}\"", words_of(new.attrs));
        }
        self.table(&["-N", &new.number.to_string(), "@"], Some(&(line + "\n")))
    }

    fn kind(&mut self, part: u32, now: &str, kind: &str) -> Result<()> {
        if now.eq_ignore_ascii_case(kind) {
            return Ok(());
        }
        self.table(&["--part-type", "@", &part.to_string(), kind], None)
    }

    fn make(&mut self, node: &str, fs: &str, label: Option<&str>, before: u64) -> Result<()> {
        let label = label.unwrap_or("");
        let upper = label.to_uppercase();
        // Windows starts from it only when it knows how far from the start it lies.
        let before = before.min(u32::MAX.into()).to_string();
        let mut args: Vec<&str> = match fs {
            "ext4" | "ext3" | "ext2" => vec!["-F", "-q"],
            "ntfs" => vec!["-Q", "-F", "-p", &before, "-H", "255", "-S", "63"],
            "fat32" => vec!["-F", "32", "-h", &before],
            "fat16" => vec!["-F", "16", "-h", &before],
            "btrfs" | "xfs" | "f2fs" | "swap" => vec!["-f"],
            _ => vec![],
        };
        if !label.is_empty() {
            args.extend(match fs {
                "fat32" | "fat16" => ["-n", &upper],
                "f2fs" => ["-l", label],
                _ => ["-L", label],
            });
        }
        args.push(node);
        self.tool(maker(fs)?.make, &args, None, &[])
    }

    fn check(&mut self, p: &Part, node: &str, repair: bool) -> Result<()> {
        match family(p) {
            // 1 and 2: errors were corrected.
            Family::Ext if repair => self.tool("e2fsck", &["-f", "-y", node], None, &[1, 2]),
            Family::Ext => self.tool("e2fsck", &["-f", "-n", node], None, &[]),
            Family::Fat if repair => self.tool("fsck.vfat", &["-a", node], None, &[1]),
            Family::Fat => self.tool("fsck.vfat", &["-n", node], None, &[]),
            Family::Ntfs if repair => self.tool("ntfsfix", &["-d", node], None, &[]),
            Family::Ntfs => self.tool("ntfsfix", &["-n", node], None, &[]),
            _ => bail!("it cannot be checked"),
        }
    }

    fn new_id(&mut self, p: &Part, node: &str) -> Result<()> {
        match family(p) {
            Family::Ext => {
                self.tool("e2fsck", &["-f", "-p", node], None, &[1])?;
                self.tool("tune2fs", &["-U", "random", node], Some("y\n"), &[])
            }
            Family::Ntfs if self.resized.contains(&p.number) => {
                self.tool("ntfslabel", &["-f", "--new-serial", node], None, &[])
            }
            Family::Ntfs => self.tool("ntfslabel", &["--new-serial", node], None, &[]),
            Family::Swap => {
                let id = read("/proc/sys/kernel/random/uuid").context("no random id")?;
                self.tool("swaplabel", &["-U", &id, node], None, &[])
            }
            Family::Fat => self.tool("fatlabel", &["-i", "-r", node], None, &[]),
            Family::Other => Ok(()),
        }
    }

    /// Make the file system as large as the partition is or will be.
    fn fit(&mut self, p: &Part, node: &str, size: u64, live: bool) -> Result<()> {
        match family(p) {
            Family::Ext => {
                if !live {
                    self.tool("e2fsck", &["-f", "-p", node], None, &[1])?;
                }
                self.tool("resize2fs", &[node, &format!("{}K", size / 1024)], None, &[])
            }
            Family::Ntfs => {
                let size = size.to_string();
                self.tool("ntfsresize", &["-ff", "--no-action", "-s", &size, node], None, &[])?;
                self.tool("ntfsresize", &["-ff", "-s", &size, node], None, &[])
            }
            Family::Swap => {
                let (label, id) = (p.label.clone().unwrap_or_default(), p.uuid.clone().unwrap_or_default());
                let mut args = vec!["-f"];
                if !label.is_empty() {
                    args.extend(["-L", &label]);
                }
                if !id.is_empty() {
                    args.extend(["-U", &id]);
                }
                let kib = (size / 1024).to_string();
                args.extend([node, &kib]);
                self.tool("mkswap", &args, None, &[])
            }
            _ if p.fs.is_none() => Ok(()),
            _ => bail!("it cannot be resized"),
        }
    }

    fn resize(&mut self, part: u32, start: u64, size: u64) -> Result<()> {
        let p = self.t.part(part)?.clone();
        let live = !p.mounts.is_empty();
        if size < p.size {
            self.on(&p, true, &mut |d, node| d.fit(&p, node, size, false))?;
        }
        if start != p.start {
            let path = self.t.path.clone();
            self.settle();
            self.copy(&path, p.start, &path, start, p.size.min(size))?;
            self.hidden(&p, start)?;
        }
        let line = format!("start={}, size={}\n", start / self.t.sector, size / self.t.sector);
        self.table(&["-N", &part.to_string(), "@"], Some(&line))?;
        if family(&p) == Family::Ntfs && size != p.size {
            self.resized.push(part);
        }
        // Its old beginning would look like a lost partition later.
        let free = if start > p.start { start - p.start } else { p.end() - p.start.max(start + size).min(p.end()) };
        if start != p.start && free > 0 {
            let path = self.t.path.clone();
            self.erase(&path, p.start, free.min(MIB), Wipe::Zero)?;
        }
        if size > p.size {
            let new = Part { start, size, ..p.clone() };
            self.on(&new, true, &mut |d, node| d.fit(&p, node, size, live))?;
        }
        Ok(())
    }

    /// NTFS and FAT write down how many sectors lie before them.
    fn hidden(&mut self, p: &Part, start: u64) -> Result<()> {
        if !matches!(family(p), Family::Ntfs | Family::Fat) {
            return Ok(());
        }
        let mut f = OpenOptions::new().read(true).write(true).open(&self.t.path)?;
        let place = SeekFrom::Start(start + 0x1c);
        let mut b = [0; 4];
        f.seek(place)?;
        f.read_exact(&mut b)?;
        if u64::from(u32::from_le_bytes(b)) == p.start / self.t.sector
            && let Ok(new) = u32::try_from(start / self.t.sector)
        {
            f.seek(place)?;
            f.write_all(&new.to_le_bytes())?;
            f.sync_all()?;
        }
        Ok(())
    }

    /// Write an image byte by byte, then read it back.
    fn image(&mut self, i: &stick::Image, verify: bool) -> Result<()> {
        let path = self.t.path.clone();
        let mut buffer = vec![0u8; CHUNK];
        let mut source = Source::open(i)?;
        let mut f = OpenOptions::new().write(true).open(&path)?;
        (self.p.done, self.p.total) = (0, source.size().unwrap_or(0));
        loop {
            let n = source.fill(&mut buffer)?;
            if n == 0 {
                break;
            }
            ensure!(self.p.done + n as u64 <= self.t.size, "unpacked, the image is larger than the stick");
            // Drives take whole sectors.
            let whole = n.next_multiple_of(self.t.sector as usize).min(CHUNK);
            buffer[n..whole].fill(0);
            f.write_all(&buffer[..whole]).with_context(|| format!("cannot write at {}", self.p.done))?;
            self.p.done += n as u64;
            self.pace();
        }
        f.sync_all()?;
        drop(f);
        self.settle();
        let size = self.p.done;
        self.say(&format!("{} were written.", size_of(size)));
        if !verify {
            return Ok(());
        }
        let (mut source, mut f, mut there) = (Source::open(i)?, File::open(&path)?, vec![0u8; CHUNK]);
        (self.p.done, self.p.total) = (0, size);
        while self.p.done < size {
            let n = source.fill(&mut buffer)?;
            ensure!(n > 0, "the image changed meanwhile");
            stick::stretch(&mut f, self.p.done, &mut there[..n])?;
            ensure!(
                there[..n] == buffer[..n],
                "the stick gives back something else than was written, near {}. It is broken",
                size_of(self.p.done)
            );
            self.p.done += n as u64;
            self.pace();
        }
        self.say("Everything was read back and is right.");
        Ok(())
    }

    fn mounted(&self, p: &Part) -> Result<Mounted> {
        if self.t.file {
            return Mounted::file(&self.t.path, Some((p.start, p.size)));
        }
        Mounted::node(&self.device(p.number)?)
    }

    /// Copy the files of a disc onto one partition, or two if a file is too large for the first.
    fn disc(&mut self, i: &stick::Image, label: Option<&str>, windows: &Windows, verify: bool) -> Result<()> {
        let disc = Mounted::file(&i.path, None)?;
        let files = stick::files(&disc.dir)?;
        let path = self.t.path.clone();
        self.table(&["@"], Some("label: gpt\n"))?;
        self.t = look(&path)?;
        let (_, end) = self.t.room();
        let end = end / MIB * MIB;
        let plain: String = i
            .label
            .as_deref()
            .unwrap_or("BOOT")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(11)
            .collect();
        let label = label.map(String::from).unwrap_or(plain);
        let mut parts = Vec::new();
        let first = files.start();
        if files.large {
            let split = MIB + stick::room(&first).max(512 * MIB);
            ensure!(split + stick::room(&files.all) <= end, "the stick is too small for this disc");
            parts.push((MIB, split - MIB, "fat32", first));
            parts.push((split, end - split, "ntfs", files.all.clone()));
        } else {
            ensure!(MIB + stick::room(&files.all) <= end, "the stick is too small for this disc");
            // FAT32 ends at 2 TiB.
            parts.push((MIB, (end - MIB).min(2 << 40), "fat32", files.all.clone()));
        }
        for (n, (start, size, fs, list)) in parts.into_iter().enumerate() {
            let p = Part { number: n as u32 + 1, start, size, kind: WINDOWS.into(), ..Part::default() };
            self.add(&p, start, size, self.t.sector)?;
            let name = if n == 0 { label.clone() } else { format!("{label}_2") };
            self.on(&p, true, &mut |d, node| d.make(node, fs, Some(&name), start / d.t.sector))?;
            self.settle();
            let to = self.mounted(&p)?;
            (self.p.done, self.p.total) = (0, list.iter().filter_map(|f| f.1).sum());
            for (f, size) in &list {
                let place = to.dir.join(f);
                if size.is_none() {
                    std::fs::create_dir_all(&place)?;
                    continue;
                }
                let mut from = File::open(disc.dir.join(f))?;
                let mut onto = File::create(&place).with_context(|| format!("cannot write {}", f.display()))?;
                let mut buffer = vec![0u8; 1 << 20];
                loop {
                    let n =
                        from.read(&mut buffer).with_context(|| format!("cannot read {} from the disc", f.display()))?;
                    if n == 0 {
                        break;
                    }
                    onto.write_all(&buffer[..n]).with_context(|| format!("cannot write {}", f.display()))?;
                    self.p.done += n as u64;
                    self.pace();
                }
            }
            if files.windows {
                stick::answers(&to.dir, windows)?;
            }
            self.say(&format!(
                "{} files are copied to partition {}. They are written out.",
                list.iter().filter(|f| f.1.is_some()).count(),
                n + 1
            ));
            to.close()?;
            self.settle();
            if verify {
                let to = self.mounted(&p)?;
                self.p.done = 0;
                for (f, _) in list.iter().filter(|f| f.1.is_some()) {
                    let good = stick::equal(&disc.dir.join(f), &to.dir.join(f), &mut |n| {
                        self.p.done += n;
                        self.pace();
                    })?;
                    ensure!(good, "{} came back different from the stick. It is broken", f.display());
                }
                to.close()?;
                self.say("Every file was read back and is right.");
            }
        }
        disc.close()
    }

    /// Write a pattern everywhere, and only then read it back: a false stick keeps the last of it.
    fn probe(&mut self) -> Result<()> {
        let path = self.t.path.clone();
        let size = self.t.size / 512 * 512;
        let mut buffer = vec![0u8; CHUNK];
        let mut f = OpenOptions::new().write(true).open(&path)?;
        (self.p.done, self.p.total) = (0, size * 2);
        while self.p.done < size {
            let n = (size - self.p.done).min(CHUNK as u64) as usize;
            stick::pattern(&mut buffer[..n], self.p.done);
            f.write_all(&buffer[..n]).with_context(|| format!("cannot write at {}", size_of(self.p.done)))?;
            self.p.done += n as u64;
            self.pace();
        }
        f.sync_all()?;
        drop(f);
        self.settle();
        let (mut f, mut there, mut at) = (File::open(&path)?, vec![0u8; CHUNK], 0);
        while at < size {
            let n = (size - at).min(CHUNK as u64) as usize;
            stick::pattern(&mut buffer[..n], at);
            stick::stretch(&mut f, at, &mut there[..n])?;
            if let Some(wrong) = (0..n).find(|i| there[*i] != buffer[*i]) {
                bail!(
                    "the stick is broken or false: it holds only the first {} rightly, not {}",
                    size_of(at + wrong as u64),
                    size_of(size)
                );
            }
            at += n as u64;
            self.p.done += n as u64;
            self.pace();
        }
        self.say(&format!("All {} hold what was written.", size_of(size)));
        self.erase(&path, 0, MIB, Wipe::Zero)
    }

    /// The device of a partition, once the kernel has made it.
    fn device(&self, number: u32) -> Result<String> {
        let digit = self.t.path.ends_with(|c: char| c.is_ascii_digit());
        let node = format!("{}{}{number}", self.t.path, if digit { "p" } else { "" });
        let began = Instant::now();
        while !Path::new(&node).exists() {
            ensure!(began.elapsed() < Duration::from_secs(20), "{node} did not appear");
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(node)
    }

    fn erase(&mut self, path: &str, at: u64, size: u64, how: Wipe) -> Result<()> {
        if how == Wipe::Discard {
            let (at, size) = (at.to_string(), size.to_string());
            return self.tool("blkdiscard", &["-f", "-o", &at, "-l", &size, path], None, &[]);
        }
        let mut f = OpenOptions::new().write(true).open(path)?;
        let mut random = File::open("/dev/urandom")?;
        let mut buffer = vec![0u8; CHUNK];
        f.seek(SeekFrom::Start(at))?;
        (self.p.done, self.p.total) = (0, size);
        while self.p.done < size {
            let n = (size - self.p.done).min(CHUNK as u64) as usize;
            if how == Wipe::Random {
                random.read_exact(&mut buffer[..n])?;
            }
            f.write_all(&buffer[..n])?;
            self.p.done += n as u64;
            self.pace();
        }
        f.sync_all()?;
        Ok(())
    }
}

/// A file that is removed when it is no longer needed.
struct Copy(PathBuf);
impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn added(before: &Table, after: &Table) -> Result<Part> {
    let new = after.parts.iter().find(|p| before.part(p.number).is_err());
    new.cloned().context("no partition was added")
}

/// The table must have become what was shown before.
fn same(is: &Table, want: &Table) -> Result<()> {
    let facts = |t: &Table| -> Vec<(u32, u64, u64, String, Option<String>)> {
        let fs = |p: &Part| p.fs.clone().filter(|_| !p.extended());
        t.parts.iter().map(|p| (p.number, p.start, p.size, p.kind.to_uppercase(), fs(p))).collect()
    };
    let (mut a, mut b) = (facts(is), facts(want));
    // What was there before it became a partition is only known now.
    a.iter_mut().zip(b.iter_mut()).filter(|(_, b)| b.4.is_none()).for_each(|(a, b)| (a.4, b.4) = (None, None));
    if is.kind != want.kind || a != b {
        bail!("the table is not what was planned, so nothing more was done. It has {a:?} in place of {b:?}");
    }
    Ok(())
}

// ---------------------------------------------------------------- lost partitions

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lost {
    pub start: u64,
    pub size: u64,
    pub fs: String,
    pub label: Option<String>,
    /// It lies inside of one that was found before it, so at most one of the two is real.
    pub inside: bool,
}

/// Look for the beginnings of file systems where no partition is.
pub fn search(path: &str, tell: &mut dyn FnMut(u64, u64)) -> Result<Vec<Lost>> {
    let t = look(path)?;
    let mut f = File::open(path).with_context(|| format!("cannot read {path}"))?;
    let gaps = if t.kind.is_some() { t.gaps() } else { vec![(0, t.size)] };
    let total: u64 = gaps.iter().map(|g| g.1).sum();
    let (mut out, mut passed, mut told): (Vec<Lost>, u64, Instant) = (Vec::new(), 0, Instant::now());
    for (start, size) in gaps {
        let end = start + size;
        // Old programs began at sector 63, all others at whole MiB.
        let old = (start == 0 || start == MIB).then_some(63 * 512);
        let steps = (0..size.div_ceil(MIB)).map(|n| start + n * MIB);
        for place in old.into_iter().chain(steps) {
            let mut head = vec![0; 70 * 1024];
            f.seek(SeekFrom::Start(place))?;
            let mut have = 0;
            while have < head.len() {
                match f.read(&mut head[have..])? {
                    0 => break,
                    n => have += n,
                }
            }
            if let Some(mut l) = begins(&head[..have], place).filter(|l| l.size >= MIB && l.start + l.size <= end) {
                l.inside = out.iter().any(|o| place < o.start + o.size);
                out.push(l);
            }
            if told.elapsed() > Duration::from_millis(400) {
                told = Instant::now();
                tell(passed + place.saturating_sub(start), total);
            }
        }
        passed += size;
    }
    Ok(out)
}

fn begins(b: &[u8], start: u64) -> Option<Lost> {
    let word = |at: usize, n: usize| -> Option<u64> {
        let v = b.get(at..at + n)?;
        Some(v.iter().rev().fold(0, |s, x| s << 8 | u64::from(*x)))
    };
    let name = |at: usize, n: usize| -> Option<String> {
        let t = String::from_utf8_lossy(b.get(at..at + n)?).trim_matches(['\0', ' ']).to_string();
        (!t.is_empty() && t != "NO NAME").then_some(t)
    };
    let round = |size: u64| size.next_multiple_of(MIB);
    let found =
        |fs: &str, size: u64, label: Option<String>| Some(Lost { start, size, fs: fs.into(), label, inside: false });
    if word(1024 + 0x38, 2)? == 0xef53 && word(1024 + 0x5a, 2)? == 0 {
        let journal = word(1024 + 0x5c, 4)? & 4 != 0;
        let new = word(1024 + 0x60, 4)? & 0x40 != 0;
        let block = 1024u64 << word(1024 + 0x18, 4)?.min(6);
        let blocks =
            word(1024 + 4, 4)? + if word(1024 + 0x60, 4)? & 0x80 != 0 { word(1024 + 0x150, 4)? << 32 } else { 0 };
        let fs = if new {
            "ext4"
        } else if journal {
            "ext3"
        } else {
            "ext2"
        };
        return found(fs, round(blocks.checked_mul(block)?), name(1024 + 0x78, 16));
    }
    if b.get(3..11)? == b"NTFS    " && word(510, 2)? == 0xaa55 {
        // The last sector is a copy of the first and is not counted.
        return found("ntfs", round((word(0x28, 8)? + 1).checked_mul(word(11, 2)?)?), None);
    }
    if b.get(3..11)? == b"EXFAT   " {
        return found("exfat", round(word(0x48, 8)?.checked_mul(1 << word(0x6c, 1)?.min(12))?), None);
    }
    let sectors = Some(word(0x13, 2)?).filter(|n| *n > 0).unwrap_or(word(0x20, 4)?);
    if word(510, 2)? == 0xaa55 && (b.get(0x52..0x57)? == b"FAT32" || b.get(0x36..0x39)? == b"FAT") {
        let wide = b.get(0x52..0x57)? == b"FAT32";
        return found("vfat", round(sectors * word(11, 2)?), name(if wide { 0x47 } else { 0x2b }, 11));
    }
    if b.get(..4)? == b"XFSB" {
        let big = |at: usize, n: usize| b.get(at..at + n).map(|v| v.iter().fold(0u64, |s, x| s << 8 | u64::from(*x)));
        return found("xfs", round(big(8, 8)?.checked_mul(big(4, 4)?)?), name(108, 12));
    }
    if b.get(4086..4096)? == b"SWAPSPACE2" {
        return found("swap", round((word(1024 + 4, 4)? + 1) * 4096), name(1024 + 28, 16));
    }
    if b.get(65536 + 0x40..65536 + 0x48) == Some(b"_BHRfS_M") {
        return found("btrfs", round(word(65536 + 0x70, 8)?), name(65536 + 0x12b, 255));
    }
    None
}

// ---------------------------------------------------------------- from the page

/// Runs one job at a time and keeps how far it is.
pub struct Changer {
    data: PathBuf,
    now: Mutex<Option<Progress>>,
    stop: AtomicBool,
    pub found: Mutex<Vec<Lost>>,
}

impl Changer {
    pub fn new(data: &Path) -> Self {
        Self {
            data: data.join("partition-tables"),
            now: Mutex::default(),
            stop: AtomicBool::new(false),
            found: Mutex::default(),
        }
    }
    pub fn state(&self) -> Option<Progress> {
        lock(&self.now).clone()
    }
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }

    /// Begin the changes in the background.
    pub fn start(self: Arc<Self>, work: Work) -> Result<()> {
        ensure!(!work.ops.is_empty(), "nothing is planned");
        let seen = preview(&work.path, &work.ops)?;
        if let Some(p) = seen.problem {
            bail!("{p}");
        }
        ensure!(seen.stamp == work.stamp, "the drive was changed in the meantime. Look at it again, then plan anew");
        let file = seen.after.file;
        self.begin(Progress { path: work.path.clone(), steps: seen.steps, ..Progress::default() })?;
        std::thread::spawn(move || {
            let me = &*self;
            let mut tell = |p: &Progress| *lock(&me.now) = Some(p.clone());
            let ended = if file {
                Ok(carry_out(&work, &me.stop, &mut tell))
            } else {
                serde_json::to_string(&work)
                    .map_err(Into::into)
                    .and_then(|w| {
                        helped(&["partitions", "--feed"], &(w + "\n"), &me.stop, &mut |l| {
                            if let Ok(p) = serde_json::from_str(l) {
                                tell(&p);
                            }
                            Ok(())
                        })
                    })
                    .and_then(|()| {
                        let p = me.state().context("no answer")?;
                        ensure!(
                            p.state != State::Running,
                            "the helper ended early, at step {}. Look at the drive before anything else",
                            p.step + 1
                        );
                        Ok(p)
                    })
            };
            let mut p = ended.unwrap_or_else(|e| Progress {
                state: State::Failed,
                problem: Some(format!("{e:#}")),
                ..me.state().unwrap_or_default()
            });
            if let Some(s) = &p.saved
                && let Err(e) = me.keep(&p.path, s)
            {
                p.log.push(format!("The old table could not be saved: {e:#}"));
            }
            *lock(&me.now) = Some(p);
        });
        Ok(())
    }

    /// Look for lost partitions in the background.
    pub fn start_search(self: Arc<Self>, path: String) -> Result<()> {
        let t = look(&path)?;
        let step = format!("Look for lost partitions on {}", t.model);
        self.begin(Progress { path: path.clone(), steps: vec![step], ..Progress::default() })?;
        lock(&self.found).clear();
        std::thread::spawn(move || {
            let me = &*self;
            let tell = |done, total| {
                if let Some(p) = lock(&me.now).as_mut() {
                    (p.done, p.total) = (done, total);
                }
            };
            let mut found = Vec::new();
            let ended = if t.file {
                search(&path, &mut |d, all| tell(d, all)).map(|f| found = f)
            } else {
                helped(&["partitions", "--search", &path], "", &me.stop, &mut |l| {
                    match serde_json::from_str::<Value>(l) {
                        Ok(Value::Array(a)) => found = serde_json::from_value(Value::Array(a))?,
                        Ok(v) => tell(v["done"].as_u64().unwrap_or(0), v["total"].as_u64().unwrap_or(0)),
                        Err(e) => bail!("the helper gave an unexpected answer: {e}"),
                    }
                    Ok(())
                })
            };
            *lock(&me.found) = found;
            if let Some(p) = lock(&me.now).as_mut() {
                p.problem = ended.err().map(|e| format!("{e:#}"));
                p.state = if p.problem.is_some() { State::Failed } else { State::Done };
                p.step = 1;
            }
        });
        Ok(())
    }

    fn begin(&self, p: Progress) -> Result<()> {
        let mut now = lock(&self.now);
        ensure!(!now.as_ref().is_some_and(|p| p.state == State::Running), "another change is still running");
        self.stop.store(false, Relaxed);
        *now = Some(p);
        Ok(())
    }

    fn keep(&self, path: &str, script: &str) -> Result<()> {
        std::fs::create_dir_all(&self.data)?;
        let name =
            path.rsplit('/').next().unwrap_or("drive").replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "_");
        let time = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        std::fs::write(self.data.join(format!("{name}_{time}.sfdisk")), script)?;
        Ok(())
    }
    /// Names of the saved tables of a drive, newest first.
    pub fn saved(&self, path: &str) -> Vec<String> {
        let own =
            |f: &PathBuf| std::fs::read_to_string(f).is_ok_and(|s| s.lines().any(|l| l == format!("device: {path}")));
        let files = std::fs::read_dir(&self.data).into_iter().flatten().flatten().map(|e| e.path()).filter(own);
        let mut names: Vec<_> = files.filter_map(|f| Some(f.file_name()?.to_string_lossy().into_owned())).collect();
        names.sort_by(|a, b| b.cmp(a));
        names.truncate(30);
        names
    }
    pub fn script(&self, name: &str) -> Result<String> {
        ensure!(!name.contains(['/', '\\']) && name.ends_with(".sfdisk"), "there is no such table");
        std::fs::read_to_string(self.data.join(name)).context("there is no such table")
    }
}

/// Run this program with the rights of the administrator, which the system asks for. Every line
/// it says goes to `each`. Its input stays open until `stop`, which it takes as a wish to end.
pub(crate) fn helped(
    args: &[&str],
    input: &str,
    stop: &AtomicBool,
    each: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<()> {
    let program = std::env::current_exe()?;
    let mut command = Command::new("pkexec");
    command.arg(&program).args(args);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().context("the system cannot ask for the password")?;
    let mut to = child.stdin.take();
    if let Some(to) = &mut to {
        let _ = to.write_all(input.as_bytes());
    }
    let lines = BufReader::new(child.stdout.take().context("no output")?).lines();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || lines.map_while(Result::ok).try_for_each(|l| send.send(l)));
    let mut heard = false;
    loop {
        if stop.load(Relaxed) {
            to = None;
            // Only the password window is open yet.
            if !heard {
                let _ = child.kill();
            }
        }
        match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(l) => {
                heard = true;
                each(&l)?;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(to);
    let status = child.wait()?;
    let mut said = String::new();
    let _ = child.stderr.take().context("no errors")?.read_to_string(&mut said);
    match status.code() {
        Some(0) => Ok(()),
        Some(126) if !heard => Err(anyhow!("no password was given, so nothing was changed")),
        _ if !heard => Err(anyhow!("the system did not give the rights, so nothing was changed. {}", said.trim())),
        _ => Err(anyhow!("the helper ended with {status}. {}", said.trim())),
    }
}

/// The helper's side: the work comes on one line, and how far it is goes out line by line. It
/// ends early only between two changes, and never because nobody listens any more.
pub fn serve() -> Result<()> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let work: Work = serde_json::from_str(&line).context("no work was given")?;
    ensure!(drive_name(&work.path).is_some(), "with these rights only drives are changed");
    let sources = work.ops.iter().filter_map(|o| match o {
        Op::Copy { from, .. } | Op::Clone { from } => Some(from),
        _ => None,
    });
    for s in sources {
        ensure!(drive_name(s).is_some(), "with these rights only drives are read");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let wish = stop.clone();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        wish.store(true, Relaxed);
    });
    carry_out(&work, &stop, &mut |p| {
        let mut out = std::io::stdout().lock();
        let _ = serde_json::to_string(p).map(|l| writeln!(out, "{l}"));
        let _ = out.flush();
    });
    Ok(())
}

/// The helper's side of the search.
pub fn serve_search(path: &str) -> Result<()> {
    ensure!(drive_name(path).is_some(), "with these rights only drives are read");
    let say = |v: Value| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    };
    let found = search(path, &mut |done, total| say(serde_json::json!({"done": done, "total": total})))?;
    say(serde_json::to_value(found)?);
    Ok(())
}

/// An empty image that takes room only where something is written.
pub fn new_image(path: &str, size: u64) -> Result<()> {
    ensure!(Path::new(path).is_absolute(), "give the whole path of the image");
    ensure!((8 * MIB..=1 << 46).contains(&size), "an image is between 8 MiB and 64 TiB large");
    let f =
        OpenOptions::new().write(true).create_new(true).open(path).with_context(|| format!("cannot make {path}"))?;
    f.set_len(size.next_multiple_of(MIB))?;
    Ok(())
}

/// Mount or unmount a partition, as a click in the file manager would.
pub fn mount(path: &str, number: u32, on: bool) -> Result<String> {
    let t = look(path)?;
    ensure!(!t.file, "an image is not mounted here");
    t.part(number)?;
    let digit = path.ends_with(|c: char| c.is_ascii_digit());
    let node = format!("{path}{}{number}", if digit { "p" } else { "" });
    let done = exec("udisksctl", &[if on { "mount" } else { "unmount" }, "-b", &node], None, Duration::from_secs(180))?;
    ensure!(done.success, "{}", done.stderr.trim());
    Ok(done.stdout.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Image(PathBuf);
    impl Drop for Image {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    impl Image {
        fn new(name: &str, mib: u64) -> Self {
            let path = std::env::temp_dir().join(format!("system-monitor-parts-{name}-{}.img", std::process::id()));
            let _ = std::fs::remove_file(&path);
            new_image(&path.to_string_lossy(), mib * MIB).unwrap();
            Self(path)
        }
        fn path(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
        fn run(&self, ops: &[Op]) -> Progress {
            let stamp = look(&self.path()).unwrap().stamp();
            let work = Work { path: self.path(), stamp, ops: ops.to_vec() };
            carry_out(&work, &AtomicBool::new(false), &mut |_| {})
        }
        fn good(&self, ops: &[Op]) -> Table {
            let p = self.run(ops);
            assert_eq!(p.state, State::Done, "{:?}\n{}", p.problem, p.log.join("\n"));
            look(&self.path()).unwrap()
        }
        /// Put a file into an ext4 partition, or compare it, without mounting.
        fn debugfs(&self, start: u64, command: &str) -> String {
            let d = exec(
                "/usr/sbin/debugfs",
                &["-w", "-R", command, &format!("{}?offset={start}", self.path())],
                None,
                SHORT,
            )
            .unwrap();
            d.stdout + &d.stderr
        }
    }
    fn ready() -> bool {
        ["sfdisk", "mkfs.ext4", "resize2fs", "mkfs.ntfs", "ntfsresize", "mkfs.vfat", "sgdisk", "debugfs"]
            .iter()
            .all(|t| tool(t).is_some())
    }
    fn table(kind: &str) -> Op {
        Op::Table { kind: kind.into() }
    }
    fn create(start: u64, size: u64, fs: &str, label: &str) -> Op {
        Op::Create {
            start: start * MIB,
            size: size * MIB,
            fs: Some(fs.into()).filter(|f: &String| !f.is_empty()),
            label: Some(label.into()),
            kind: None,
        }
    }

    #[test]
    fn files_survive_moving_and_resizing() {
        if !ready() {
            return;
        }
        let i = Image::new("move", 200);
        i.good(&[table("gpt"), create(1, 60, "ext4", "data")]);
        let text = i.0.with_extension("txt");
        let body: String = (0..200_000).map(|n| format!("line {n}\n")).collect();
        std::fs::write(&text, &body).unwrap();
        i.debugfs(MIB, &format!("write {} file.txt", text.display()));
        let whole = |start: u64| i.debugfs(start, "cat file.txt").contains(&body);
        assert!(whole(MIB));
        // Right onto itself, left onto itself, larger, smaller, and both at once.
        for (start, size) in [(20, 60), (5, 60), (5, 150), (5, 40), (30, 100), (2, 30)] {
            let t = i.good(&[
                Op::Resize { part: 1, start: start * MIB, size: size * MIB },
                Op::Check { part: 1, repair: false },
            ]);
            assert_eq!(
                (t.parts[0].start, t.parts[0].size, t.parts[0].label.as_deref()),
                (start * MIB, size * MIB, Some("data"))
            );
            assert!(whole(start * MIB), "lost at {start}");
        }
        let id = look(&i.path()).unwrap().parts[0].uuid.clone();
        let t = i.good(&[Op::Copy { from: i.path(), from_part: 1, start: 100 * MIB, size: 50 * MIB }]);
        assert!(whole(100 * MIB) && t.parts[1].uuid.is_some() && t.parts[1].uuid != id);
        std::fs::remove_file(text).unwrap();
    }

    #[test]
    fn windows_file_systems() {
        if !ready() {
            return;
        }
        let i = Image::new("windows", 160);
        let t = i.good(&[table("gpt"), create(1, 50, "fat32", "efi"), create(51, 40, "ntfs", "Win dows")]);
        assert_eq!((t.parts[0].fs.as_deref(), t.parts[1].fs.as_deref()), (Some("vfat"), Some("ntfs")));
        assert_eq!((t.parts[0].kind.as_str(), t.parts[1].label.as_deref()), (WINDOWS, Some("Win dows")));
        let hidden = |start: u64| {
            let mut f = File::open(&i.0).unwrap();
            let mut b = [0; 4];
            f.seek(SeekFrom::Start(start * MIB + 0x1c)).unwrap();
            f.read_exact(&mut b).unwrap();
            u64::from(u32::from_le_bytes(b))
        };
        assert_eq!((hidden(1), hidden(51)), (2048, 51 * 2048));
        i.good(&[
            Op::Resize { part: 2, start: 60 * MIB, size: 90 * MIB },
            Op::Label { part: 1, label: "boot".into() },
            Op::NewId { part: 1 },
            Op::NewId { part: 2 },
            Op::Kind { part: 1, kind: EFI.into() },
            Op::Check { part: 1, repair: false },
            Op::Check { part: 2, repair: true },
        ]);
        assert_eq!(hidden(60), 60 * 2048);
        // Fat stays as large as it is, and an ESP stays one when it is formatted.
        assert!(i.run(&[Op::Resize { part: 1, start: MIB, size: 40 * MIB }]).problem.unwrap().contains("not resized"));
        let t = i.good(&[
            Op::Format { part: 1, fs: "fat16".into(), label: None },
            Op::Resize { part: 2, start: 60 * MIB, size: 30 * MIB },
        ]);
        assert_eq!((t.parts[0].kind.as_str(), t.parts[1].size), (EFI, 30 * MIB));
    }

    #[test]
    fn tables_change_and_come_back() {
        if !ready() {
            return;
        }
        let i = Image::new("tables", 120);
        let t = i.good(&[
            table("dos"),
            create(1, 20, "ext4", "one"),
            create(30, 20, "swap", "two"),
            Op::Flag { part: 1, flag: "active".into(), on: true },
        ]);
        assert!(t.parts[0].active && t.parts[1].kind == "82");
        let t = i.good(&[Op::Convert { kind: "gpt".into() }]);
        assert_eq!((t.kind.as_deref(), t.parts[0].kind.as_str(), t.parts[1].kind.as_str()), (Some("gpt"), LINUX, SWAP));
        let t = i.good(&[
            Op::Title { part: 1, title: "My system".into() },
            Op::Flag { part: 1, flag: "hidden".into(), on: true },
            Op::Flag { part: 1, flag: "legacy_boot".into(), on: true },
            Op::Resize { part: 2, start: 40 * MIB, size: 30 * MIB },
        ]);
        assert_eq!((t.parts[0].title.as_deref(), t.parts[0].attrs), (Some("My system"), 1 << 62 | 4));
        // The kind, name and id of a partition stay when it is resized.
        assert_eq!(t.parts[1].kind, SWAP);
        let gone = i.run(&[Op::Delete { part: 1 }, Op::Delete { part: 2 }]);
        assert!(look(&i.path()).unwrap().parts.is_empty());
        let found = search(&i.path(), &mut |_, _| {}).unwrap();
        let names: Vec<_> =
            found.iter().map(|l| (l.fs.as_str(), l.start / MIB, l.size / MIB, l.label.as_deref())).collect();
        assert_eq!(names, [("ext4", 1, 20, Some("one")), ("swap", 40, 30, Some("two"))]);
        let back = i.good(&[Op::Restore { script: gone.saved.unwrap() }]);
        assert_eq!(back.parts, t.parts);
        let t = i.good(&[Op::Convert { kind: "dos".into() }]);
        assert_eq!((t.kind.as_deref(), t.parts[0].kind.as_str(), t.parts[1].kind.as_str()), (Some("dos"), "83", "82"));
    }

    #[test]
    fn a_drive_is_cloned_and_wiped() {
        if !ready() {
            return;
        }
        let (a, b, small) = (Image::new("from", 80), Image::new("to", 120), Image::new("small", 40));
        let t = a.good(&[table("gpt"), create(1, 30, "ext4", "x"), create(40, 20, "ntfs", "y")]);
        let c = b.good(&[Op::Clone { from: a.path() }]);
        assert_eq!(t.parts, c.parts);
        let t = b.good(&[Op::Resize { part: 2, start: 40 * MIB, size: 79 * MIB }]);
        assert_eq!(t.gaps(), [(31 * MIB, 9 * MIB)]);
        assert!(small.run(&[Op::Clone { from: a.path() }]).problem.unwrap().contains("too small"));
        assert_eq!(a.good(&[Op::Wipe { part: Some(1), how: Wipe::Random }]).parts[0].fs, None);
        assert_eq!(a.good(&[Op::Wipe { part: None, how: Wipe::Zero }]).kind, None);
    }

    /// Reads the drives of the PC that runs the tests.
    #[test]
    fn no_partition_of_a_real_drive_is_overlooked() {
        let mut all = 0;
        for d in std::fs::read_dir("/sys/block").into_iter().flatten().flatten() {
            let path = format!("/dev/{}", d.file_name().to_string_lossy());
            if drive_name(&path).is_none() || read_num(d.path().join("size")) == Some(0.0) {
                continue;
            }
            let t = look(&path).unwrap();
            let there = std::fs::read_dir(d.path()).unwrap().flatten().filter(|p| p.path().join("partition").exists());
            assert_eq!(t.parts.len(), there.count(), "{path}");
            all += t.parts.len();
            let root = t.parts.iter().find(|p| p.mounts.iter().any(|m| m == "/"));
            if let Some(r) = root {
                let n = r.number;
                for op in [
                    Op::Delete { part: n },
                    table("gpt"),
                    Op::Wipe { part: None, how: Wipe::Zero },
                    Op::Format { part: n, fs: "ext4".into(), label: None },
                ] {
                    assert!(plan(&mut t.clone(), &op).is_err(), "{op:?}");
                }
            }
        }
        println!("{all} partitions");
    }

    fn boot(image: &Path) -> Op {
        let image = image.to_string_lossy().into_owned();
        Op::Boot { image, how: How::Auto, sha256: None, label: None, windows: Windows::default(), verify: true }
    }

    #[test]
    fn sticks_from_images() {
        if !ready() {
            return;
        }
        let (a, b) = (Image::new("boot-from", 24), Image::new("boot-to", 40));
        assert!(b.run(&[boot(&a.0)]).problem.unwrap().contains("tells that a PC can start"));
        a.good(&[table("dos"), create(1, 20, "ext4", "live")]);
        assert_eq!(b.good(&[table("gpt"), boot(&a.0)]).parts, look(&a.path()).unwrap().parts);
        let packed = a.0.with_extension("img.gz");
        std::fs::write(&packed, Command::new("gzip").args(["-c", &a.path()]).output().unwrap().stdout).unwrap();
        assert_eq!(b.good(&[Op::Probe, boot(&packed)]).parts.len(), 1);
        // A packed image that is too large, and one that is cut off.
        let small = Image::new("boot-small", 16);
        assert!(small.run(&[boot(&packed)]).problem.unwrap().contains("larger than the stick"));
        let all = std::fs::read(&packed).unwrap();
        std::fs::write(&packed, &all[..all.len() / 2]).unwrap();
        assert!(b.run(&[boot(&packed)]).problem.unwrap().contains("damaged"));
        std::fs::remove_file(packed).unwrap();
        let Op::Boot { image, how, label, windows, verify, .. } = boot(&a.0) else { unreachable!() };
        let wrong = Op::Boot { image, how, sha256: Some("0".repeat(64)), label, windows, verify };
        assert!(b.run(&[wrong]).problem.unwrap().contains("checksum"));
    }

    /// Mounts images through the desktop's disk service, so it only runs when asked for:
    /// SM_TEST_DISC=file.iso SM_TEST_STICK=stick.img cargo test -- --ignored windows_stick
    #[test]
    #[ignore = "mounts images on the desktop"]
    fn windows_stick() {
        let get = |k: &str| PathBuf::from(std::env::var(k).unwrap());
        let i = Image(get("SM_TEST_STICK"));
        let Op::Boot { image, sha256, label, verify, .. } = boot(&get("SM_TEST_DISC")) else { unreachable!() };
        let windows = Windows { any_pc: true, local_account: true, no_tracking: true };
        let t = i.good(&[Op::Boot { image, how: How::Files, sha256, label, windows, verify }]);
        println!("{:#?}", t.parts);
        std::mem::forget(i);
    }

    #[test]
    fn what_cannot_be_is_refused_before_anything_happens() {
        if !ready() {
            return;
        }
        let i = Image::new("refused", 64);
        let t = i.good(&[table("gpt"), create(1, 20, "ext4", "a"), create(30, 20, "ext4", "b")]);
        let why = |ops: &[Op]| {
            let p = i.run(ops);
            assert_eq!((p.state, look(&i.path()).unwrap()), (State::Failed, t.clone()), "{:?}", p.problem);
            p.problem.unwrap()
        };
        assert!(why(&[Op::Delete { part: 1 }, create(40, 10, "ext4", "")]).contains("overlaps partition 2"));
        assert!(why(&[Op::Resize { part: 1, start: MIB, size: 40 * MIB }]).contains("overlaps"));
        assert!(why(&[create(51, 20, "", "")]).contains("outside"));
        assert!(why(&[Op::Format { part: 1, fs: "ext4".into(), label: Some("-O x".into()) }]).contains("label"));
        assert!(why(&[Op::Format { part: 1, fs: "../x".into(), label: None }]).contains("cannot be made"));
        assert!(why(&[Op::Kind { part: 1, kind: "83".into() }]).contains("no kind"));
        assert!(why(&[Op::Title { part: 9, title: "x".into() }]).contains("no partition 9"));
        let old = Work { path: i.path(), stamp: "other".into(), ops: vec![Op::Delete { part: 1 }] };
        assert!(carry_out(&old, &AtomicBool::new(false), &mut |_| {}).problem.unwrap().contains("in the meantime"));
        // In use: nothing but room at the end of ext4.
        let mut used = t.clone();
        used.parts[0].mounts = vec!["/".into()];
        assert!(plan(&mut used.clone(), &Op::Delete { part: 1 }).unwrap_err().to_string().contains("USB stick"));
        assert!(plan(&mut used.clone(), &table("gpt")).is_err());
        assert!(plan(&mut used.clone(), &Op::Resize { part: 1, start: MIB, size: 10 * MIB }).is_err());
        assert!(plan(&mut used, &Op::Resize { part: 1, start: MIB, size: 29 * MIB }).is_ok());
        for path in ["/dev/sda1", "/dev/../etc/passwd", "/dev/loop0", "relative.img"] {
            assert!(look(path).is_err(), "{path}");
        }
        // Stopped before it began.
        let work = Work { path: i.path(), stamp: t.stamp(), ops: vec![Op::Delete { part: 1 }] };
        assert_eq!(carry_out(&work, &AtomicBool::new(true), &mut |_| {}).state, State::Stopped);
        assert_eq!(look(&i.path()).unwrap(), t);
    }
}
