//! What a drive and its partitions tell about themselves: the partition table, the errors that
//! each file system has on record, and the counters of the drive's whole life. Only reads.
//! Much of it is open to everyone; the rest is read by a helper after the system asked for the
//! password.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::details::Group;
use crate::hub::lock;
use crate::model::{Kind, format_value};
use crate::util::{exec, now_ms, run};

const LIMIT: Duration = Duration::from_secs(20);
/// Time to type a password, and for a slow drive to answer.
const PATIENCE: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FsState {
    /// It has no errors on record.
    Ok,
    /// Errors were found while it was in use.
    Errors,
    /// It was not closed properly, or is marked for a check.
    Dirty,
    /// Its record can only be read with more rights.
    #[default]
    Unknown,
    /// There is no file system, or its kind keeps no such record.
    None,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FsCheck {
    pub state: FsState,
    pub text: String,
    pub errors: Option<u64>,
    /// When the last error happened.
    pub last: Option<u64>,
    /// When a helper read it; empty when it was read just now.
    pub read: Option<u64>,
    /// Room that is not in use, as the file system itself counts it.
    pub free: Option<u64>,
}

impl FsCheck {
    fn new(state: FsState, text: impl Into<String>) -> Self {
        Self { state, text: text.into(), ..Self::default() }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Partition {
    pub name: String,
    pub start: Option<u64>,
    pub size: u64,
    /// The kind of partition that its table says, and the name it has there.
    pub kind: Option<String>,
    pub title: Option<String>,
    pub id: Option<String>,
    pub fs: Option<String>,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub mounts: Vec<String>,
    pub read_only: bool,
    pub used: Option<u64>,
    pub free: Option<u64>,
    /// Written to the file system since it was made, where it keeps count (ext4).
    pub written: Option<u64>,
    /// For what lies inside of another one, such as an encrypted volume.
    pub inside: Option<String>,
    pub check: FsCheck,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Layout {
    pub path: String,
    pub model: String,
    pub size: u64,
    /// "GPT", "MBR" or nothing.
    pub table: Option<String>,
    pub id: Option<String>,
    pub parts: Vec<Partition>,
}

// ---------------------------------------------------------------- partitions

/// All drives with their partitions. Optical drives, images and memory are left out.
pub fn layouts() -> Result<Vec<Layout>> {
    ensure!(cfg!(target_os = "linux"), "partitions are only read on Linux");
    const ALL: &str = "NAME,KNAME,TYPE,MODEL,SIZE,RO,FSTYPE,LABEL,UUID,PTTYPE,PTUUID,PARTTYPENAME,PARTLABEL,PARTUUID,START,FSVER,FSUSED,FSAVAIL,MOUNTPOINTS";
    const OLD: &str = "NAME,KNAME,TYPE,MODEL,SIZE,RO,FSTYPE,LABEL,UUID,PTTYPE,PARTLABEL,PARTUUID,MOUNTPOINT";
    for columns in [ALL, OLD] {
        // Without loop devices and memory.
        let text = run("lsblk", &["-J", "-b", "-e", "1,7,11", "-o", columns], LIMIT)?;
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            return Ok(parse(&v));
        }
    }
    bail!("lsblk did not list the drives")
}

/// Old versions write numbers as text.
fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
fn word(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

fn parse(v: &Value) -> Vec<Layout> {
    let drives = v["blockdevices"].as_array().into_iter().flatten().filter(|d| d["type"] == "disk");
    let one = |d: &Value| {
        let name = word(&d["name"])?;
        let mut parts = Vec::new();
        if !d["fstype"].is_null() {
            // A file system without a partition table, as on many memory cards.
            parts.push(partition(d, None)?);
        }
        inside(d, None, &mut parts);
        parts.sort_by_key(|p| p.start.unwrap_or(u64::MAX));
        let table = word(&d["pttype"]).map(|t| match t.as_str() {
            "gpt" => "GPT".into(),
            "dos" => "MBR".into(),
            _ => t,
        });
        Some(Layout {
            path: format!("/dev/{name}"),
            model: word(&d["model"]).unwrap_or_else(|| name.clone()),
            size: number(&d["size"])?,
            table,
            id: word(&d["ptuuid"]),
            parts,
        })
    };
    drives.filter_map(one).filter(|l| l.size > 0).collect()
}

fn inside(d: &Value, parent: Option<&str>, out: &mut Vec<Partition>) {
    for c in d["children"].as_array().into_iter().flatten() {
        if let Some(p) = partition(c, parent) {
            let name = p.name.clone();
            out.push(p);
            inside(c, Some(&name), out);
        }
    }
}

fn partition(p: &Value, parent: Option<&str>) -> Option<Partition> {
    let mounts = p["mountpoints"].as_array().map(|m| m.iter().filter_map(word).collect());
    let version = word(&p["fsver"]).filter(|v| v.starts_with("FAT"));
    let ro = &p["ro"];
    Some(Partition {
        name: word(&p["kname"]).or_else(|| word(&p["name"]))?,
        // Sectors of 512 bytes, whatever the drive uses.
        start: number(&p["start"]).map(|s| s * 512),
        size: number(&p["size"])?,
        kind: word(&p["parttypename"]),
        title: word(&p["partlabel"]),
        id: word(&p["partuuid"]),
        fs: version.or_else(|| word(&p["fstype"])),
        label: word(&p["label"]),
        uuid: word(&p["uuid"]),
        mounts: mounts.unwrap_or_else(|| word(&p["mountpoint"]).into_iter().collect()),
        read_only: ro.as_bool().unwrap_or(ro == "1"),
        used: number(&p["fsused"]),
        free: number(&p["fsavail"]),
        written: None,
        inside: parent.map(String::from),
        check: FsCheck::default(),
    })
}

// ---------------------------------------------------------------- errors of file systems

/// What a file system has on record, as far as the rights of this process go.
fn look_at(p: &mut Partition) {
    let Some(fs) = p.fs.clone().map(|f| f.to_lowercase()) else {
        p.check = FsCheck::new(FsState::None, "There is no file system that this PC knows.");
        return;
    };
    let read = |path: String| std::fs::read_to_string(path).ok().map(|t| t.trim().to_string());
    if fs.starts_with("ext") {
        let own = |file: &str| read(format!("/sys/fs/ext4/{}/{file}", p.name))?.parse::<u64>().ok();
        p.written = own("lifetime_write_kbytes").map(|k| k * 1024);
        if let Some(errors) = own("errors_count") {
            p.check = counted(errors, own("last_error_time").filter(|t| *t > 0).map(|t| t * 1000));
            return;
        }
    }
    if fs == "btrfs"
        && let Some(id) = &p.uuid
        && let Ok(devices) = std::fs::read_dir(format!("/sys/fs/btrfs/{id}/devinfo"))
    {
        let stats = devices.flatten().filter_map(|d| std::fs::read_to_string(d.path().join("error_stats")).ok());
        let errors = stats
            .flat_map(|s| s.lines().filter_map(|l| l.split(' ').nth(1)?.parse::<u64>().ok()).collect::<Vec<_>>())
            .sum();
        p.check = counted(errors, None);
        return;
    }
    if !["ext", "ntfs", "exfat", "vfat", "fat", "xfs"].iter().any(|k| fs.starts_with(k)) {
        let what = p.fs.as_deref().unwrap_or("It");
        p.check = FsCheck::new(FsState::None, format!("{what} keeps no record of errors that can be read here."));
        return;
    }
    p.check = match std::fs::File::open(format!("/dev/{}", p.name)) {
        Ok(mut f) => {
            let mut c = record(&mut f, &fs, !p.mounts.is_empty())
                .unwrap_or_else(|e| FsCheck::new(FsState::Unknown, format!("Its record could not be read: {e:#}.")));
            // While it is mounted, the kernel knows better.
            if p.mounts.is_empty() {
                c.free = room(&mut f, &fs, 0).ok().flatten();
            }
            c
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            FsCheck::new(FsState::Unknown, "Only an administrator can read its record.")
        }
        Err(e) => FsCheck::new(FsState::Unknown, format!("It could not be opened: {e}.")),
    };
}

fn counted(errors: u64, last: Option<u64>) -> FsCheck {
    let text = match errors {
        0 => "No errors on record.".to_string(),
        1 => "1 error on record.".into(),
        n => format!("{n} errors on record."),
    };
    let state = if errors > 0 { FsState::Errors } else { FsState::Ok };
    FsCheck { state, text, errors: Some(errors), last, ..FsCheck::default() }
}

fn le(b: &[u8], at: usize, len: usize) -> u64 {
    b[at..at + len].iter().rev().fold(0, |v, x| v << 8 | u64::from(*x))
}

/// How much of a file system that begins at `start` is free, as far as it says so.
pub fn room(f: &mut (impl Read + Seek), fs: &str, start: u64) -> Result<Option<u64>> {
    let mut at = |place: u64, len: usize| -> Result<Vec<u8>> {
        let mut b = vec![0; len];
        f.seek(SeekFrom::Start(start.checked_add(place).context("it is damaged")?))?;
        f.read_exact(&mut b)?;
        Ok(b)
    };
    let big = |b: &[u8], at: usize, len: usize| b[at..at + len].iter().fold(0u64, |v, x| v << 8 | u64::from(*x));
    Ok(match fs {
        "ext2" | "ext3" | "ext4" => {
            let b = at(1024, 1024)?;
            ensure!(le(&b, 0x38, 2) == 0xef53, "no ext");
            let wide = le(&b, 0x60, 4) & 0x80 != 0;
            let blocks = le(&b, 12, 4) | if wide { le(&b, 0x158, 4) << 32 } else { 0 };
            blocks.checked_mul(1024 << le(&b, 24, 4).min(10))
        }
        "btrfs" => {
            let b = at(0x10000, 0x80)?;
            ensure!(&b[0x40..0x48] == b"_BHRfS_M", "no btrfs");
            le(&b, 0x70, 8).checked_sub(le(&b, 0x78, 8))
        }
        "xfs" => {
            let b = at(0, 512)?;
            ensure!(&b[..4] == b"XFSB", "no xfs");
            big(&b, 144, 8).checked_mul(big(&b, 4, 4))
        }
        "exfat" => {
            let b = at(0, 512)?;
            ensure!(&b[3..8] == b"EXFAT", "no exfat");
            let size = le(&b, 72, 8).checked_mul(1 << b[108].min(12)).context("it is damaged")?;
            // It keeps only whole percents, and 255 if it does not know.
            (b[112] <= 100).then(|| size / 100 * u64::from(100 - b[112]))
        }
        "ntfs" => {
            let b = at(0, 512)?;
            ensure!(&b[3..7] == b"NTFS", "no ntfs");
            let sector = le(&b, 11, 2);
            let per = if b[13] <= 128 { u64::from(b[13]) } else { 1 << (256 - u32::from(b[13])).min(20) };
            let cluster = sector * per;
            ensure!((512..=2 << 20).contains(&cluster), "it is damaged");
            let clusters = le(&b, 0x28, 8) / per;
            let size =
                if b[0x40] < 128 { u64::from(b[0x40]) * cluster } else { 1 << (256 - u32::from(b[0x40])).min(20) };
            ensure!((512..=65536).contains(&size), "it is damaged");
            // The seventh file is the map of what is in use.
            let map =
                le(&b, 0x30, 8).checked_mul(cluster).and_then(|m| m.checked_add(6 * size)).context("it is damaged")?;
            let mut r = at(map, size as usize)?;
            ensure!(&r[..4] == b"FILE", "it is damaged");
            // The last two bytes of every sector are kept elsewhere.
            let (fix, count) = (le(&r, 4, 2) as usize, le(&r, 6, 2) as usize);
            for n in 1..count {
                let (from, to) = (fix + 2 * n, n * 512 - 2);
                ensure!(from + 2 <= r.len() && to + 2 <= r.len(), "it is damaged");
                r.copy_within(from..from + 2, to);
            }
            let mut place = le(&r, 0x14, 2) as usize;
            while place + 0x40 <= r.len() && le(&r, place, 4) != 0x80 {
                ensure!(le(&r, place, 4) != 0xffff_ffff && le(&r, place + 4, 4) >= 0x18, "it is damaged");
                place += le(&r, place + 4, 4) as usize;
            }
            ensure!(place + 0x40 <= r.len() && r[place + 8] == 1, "the map is somewhere else");
            let (mut run, mut from, mut left, mut used) =
                (place + le(&r, place + 0x20, 2) as usize, 0i64, clusters, 0u64);
            while left > 0 && run < r.len() && r[run] != 0 {
                let (a, b) = (usize::from(r[run] & 15), usize::from(r[run] >> 4));
                ensure!(a <= 8 && (1..=8).contains(&b) && run + 1 + a + b <= r.len(), "it is damaged");
                let (length, step) = (le(&r, run + 1, a), le(&r, run + 1 + a, b));
                let shift = 64 - 8 * b as u32;
                from += (step << shift) as i64 >> shift;
                run += 1 + a + b;
                let mut byte =
                    u64::try_from(from).ok().and_then(|f| f.checked_mul(cluster)).context("it is damaged")?;
                let end = byte.saturating_add(length.saturating_mul(cluster));
                while byte < end && left > 0 {
                    let some = at(byte, (end - byte).min(1 << 20) as usize)?;
                    byte += some.len() as u64;
                    for x in some {
                        let own = if left >= 8 { x } else { x & ((1 << left) - 1) };
                        used += u64::from(own.count_ones());
                        left = left.saturating_sub(8);
                        if left == 0 {
                            break;
                        }
                    }
                }
            }
            ensure!(left == 0, "the map is not whole");
            Some((clusters - used) * cluster)
        }
        _ if fs == "vfat" || fs.starts_with("fat") => {
            let b = at(0, 512)?;
            let (sector, per) = (le(&b, 11, 2), u64::from(b[13]));
            ensure!((512..=4096).contains(&sector) && per > 0, "it is damaged");
            if le(&b, 0x16, 2) == 0 {
                let i = at(le(&b, 48, 2) * sector, 512)?;
                let n = le(&i, 488, 4);
                (&i[484..488] == b"rrAa" && n != 0xffff_ffff).then_some(n * per * sector)
            } else {
                // FAT12 and FAT16 keep no number, but their tables are small.
                let (sectors, table) = (le(&b, 19, 2).max(le(&b, 32, 4)), le(&b, 0x16, 2) * sector);
                let before = le(&b, 14, 2) + u64::from(b[16]) * le(&b, 0x16, 2) + (le(&b, 17, 2) * 32).div_ceil(sector);
                let clusters = sectors.saturating_sub(before) / per;
                let t = at(le(&b, 14, 2) * sector, table as usize)?;
                let one = |n: usize| {
                    if clusters < 4085 {
                        let x = n * 3 / 2;
                        (le(&t, x, 2) >> (4 * (n % 2))) & 0xfff
                    } else {
                        le(&t, n * 2, 2)
                    }
                };
                ensure!(
                    clusters < 65_525 && (clusters as usize + 2) * if clusters < 4085 { 3 } else { 4 } / 2 < t.len(),
                    "it is damaged"
                );
                Some((2..clusters as usize + 2).filter(|n| one(*n) == 0).count() as u64 * per * sector)
            }
        }
        _ => None,
    })
}

/// Read the marks that file systems keep in their first sectors. Nothing is repaired or written.
fn record(f: &mut (impl Read + Seek), fs: &str, mounted: bool) -> Result<FsCheck> {
    let mut at = |place: u64, len: usize| -> Result<Vec<u8>> {
        let mut b = vec![0; len];
        f.seek(SeekFrom::Start(place))?;
        f.read_exact(&mut b)?;
        Ok(b)
    };
    let fine = || FsCheck::new(FsState::Ok, "No errors on record.");
    // While it is mounted, it is of course not closed.
    let open = |clean: bool| {
        if clean || mounted {
            fine()
        } else {
            FsCheck::new(FsState::Dirty, "It was not closed properly the last time.")
        }
    };
    let first = at(0, 512)?;
    match fs {
        "ext2" | "ext3" | "ext4" => {
            let b = at(1024, 1024)?;
            ensure!(le(&b, 0x38, 2) == 0xef53, "the start of the file system is damaged");
            let (state, errors) = (le(&b, 0x3a, 2), le(&b, 0x194, 4));
            let last = Some(le(&b, 0x1cc, 4) * 1000).filter(|t| *t > 0);
            if errors > 0 {
                return Ok(counted(errors, last));
            }
            if state & 2 != 0 {
                return Ok(FsCheck::new(FsState::Errors, "It is marked as having errors."));
            }
            let recovery = le(&b, 0x60, 4) & 4 != 0;
            Ok(open(state & 1 != 0 && !recovery))
        }
        "ntfs" => {
            ensure!(&first[3..7] == b"NTFS", "the start of the file system is damaged");
            let power = |v: u8, unit: u64| {
                if v < 128 { u64::from(v) * unit } else { 1u64.checked_shl(256 - u32::from(v)).unwrap_or(0) }
            };
            let sector = le(&first, 0x0b, 2);
            let cluster = match first[0x0d] {
                v @ 0..=128 => u64::from(v) * sector,
                v => (1u64 << (256 - u32::from(v)).min(20)) * sector,
            };
            let size = power(first[0x40], cluster);
            ensure!((512..=65536).contains(&size) && cluster > 0, "the start of the file system is damaged");
            let table = le(&first, 0x30, 8).checked_mul(cluster).context("the start of the file system is damaged")?;
            // The fourth file of the table is the volume itself.
            let b = at(table + 3 * size, size as usize)?;
            ensure!(&b[..4] == b"FILE", "the list of files is damaged");
            let mut place = le(&b, 0x14, 2) as usize;
            while place + 0x18 <= b.len() && le(&b, place, 4) != 0xffff_ffff {
                let len = le(&b, place + 4, 4) as usize;
                if le(&b, place, 4) == 0x70 {
                    let value = place + le(&b, place + 0x14, 2) as usize;
                    ensure!(value + 12 <= b.len(), "the list of files is damaged");
                    let dirty = le(&b, value + 10, 2) & 1 != 0;
                    return Ok(if dirty {
                        FsCheck::new(
                            FsState::Dirty,
                            "It is marked for a check: Windows found an error, or it was not closed properly.",
                        )
                    } else {
                        fine()
                    });
                }
                ensure!(len >= 0x18, "the list of files is damaged");
                place += len;
            }
            bail!("the volume has no information about itself")
        }
        "exfat" => {
            ensure!(&first[3..8] == b"EXFAT", "the start of the file system is damaged");
            let flags = le(&first, 106, 2);
            Ok(if flags & 4 != 0 {
                FsCheck::new(FsState::Errors, "It is marked as having had reading or writing errors.")
            } else {
                open(flags & 2 == 0)
            })
        }
        _ if fs == "vfat" || fs.starts_with("fat") => {
            let sector = le(&first, 0x0b, 2);
            ensure!((512..=4096).contains(&sector) && first[0x0d] > 0, "the start of the file system is damaged");
            let wide = le(&first, 0x16, 2) == 0;
            let table = le(&first, 0x0e, 2) * sector;
            // The second entry of the table has a bit for a clean end, and one for no errors.
            let (clean, good) = if wide {
                let e = le(&at(table + 4, 4)?, 0, 4);
                (e & 0x0800_0000 != 0, e & 0x0400_0000 != 0)
            } else {
                let sectors = le(&first, 0x13, 2).max(le(&first, 0x20, 4));
                let before = le(&first, 0x0e, 2)
                    + u64::from(first[0x10]) * le(&first, 0x16, 2)
                    + (le(&first, 0x11, 2) * 32).div_ceil(sector);
                if sectors.saturating_sub(before) / u64::from(first[0x0d]) < 4085 {
                    return Ok(FsCheck::new(FsState::None, "FAT12 keeps no record of errors."));
                }
                let e = le(&at(table + 2, 2)?, 0, 2);
                (e & 0x8000 != 0, e & 0x4000 != 0)
            };
            // Linux has a mark of its own.
            let linux = first[if wide { 0x41 } else { 0x25 }] & 1 != 0;
            Ok(if good {
                open(clean && !linux)
            } else {
                FsCheck::new(FsState::Errors, "It is marked as having had reading or writing errors.")
            })
        }
        "xfs" => {
            ensure!(&first[..4] == b"XFSB", "the start of the file system is damaged");
            let repair = first[0xdb] & 0x10 != 0 && first[0x65] & 15 == 5;
            Ok(if repair {
                FsCheck::new(FsState::Errors, "It is marked as in need of a repair.")
            } else {
                FsCheck::new(FsState::None, "XFS counts no errors; those it meets are in the system's log.")
            })
        }
        _ => Ok(FsCheck::new(FsState::None, format!("{fs} keeps no record of errors that can be read here."))),
    }
}

// ---------------------------------------------------------------- the life of a drive

/// What smartctl says of a drive, or the disk service of the desktop, which needs no rights.
fn smart(path: &str) -> Result<Value> {
    let program = ["/usr/sbin/smartctl", "/usr/local/sbin/smartctl", "/usr/bin/smartctl", "/sbin/smartctl"];
    let program = program.into_iter().find(|p| Path::new(p).exists()).unwrap_or("smartctl");
    let said = match run(program, &["-j", "-x", path], Duration::from_secs(60)) {
        Ok(text) => {
            let v: Value = serde_json::from_str(&text).context("smartctl gave an unexpected answer")?;
            if v["model_name"].is_string() || v["device"]["protocol"].is_string() && v["smart_status"].is_object() {
                return Ok(v);
            }
            let first = v["smartctl"]["messages"][0]["string"].as_str().unwrap_or("smartctl said nothing").to_string();
            if first.contains("Permission denied") { "Only an administrator can read it.".into() } else { first }
        }
        Err(_) => "It needs smartctl. Install the smartmontools package.".to_string(),
    };
    udisks(path).with_context(|| said)
}

/// The disk service has read the drive already. Its answer in the words of smartctl.
#[cfg(target_os = "linux")]
pub fn udisks(path: &str) -> Option<Value> {
    const NAME: &str = "org.freedesktop.UDisks2";
    let call = |object: &str, interface: &str, rest: &[&str]| {
        let mut args = vec!["--json=short", "call", NAME, object, interface];
        args.extend(rest);
        serde_json::from_str::<Value>(&run("busctl", &args, LIMIT).ok()?).ok()
    };
    let all = |object: &str, of: &str| {
        let v = call(object, "org.freedesktop.DBus.Properties", &["GetAll", "s", &format!("{NAME}.{of}")])?;
        Some(v["data"][0].clone())
    };
    let kernel = path.strip_prefix("/dev/")?;
    ensure_plain(kernel).ok()?;
    let block = all(&format!("/org/freedesktop/UDisks2/block_devices/{kernel}"), "Block")?;
    let object = block["Drive"]["data"].as_str().filter(|d| d.len() > 1)?.to_string();
    let (drive, ata) = (all(&object, "Drive")?, all(&object, "Drive.Ata")?);
    if ata["SmartEnabled"]["data"] != true || ata["SmartUpdated"]["data"].as_u64().unwrap_or(0) == 0 {
        return None;
    }
    let table = call(&object, &format!("{NAME}.Drive.Ata"), &["SmartGetAttributes", "a{sv}", "0"])?;
    Some(in_smartctl_words(&drive, &ata, &table["data"][0]))
}
#[cfg(not(target_os = "linux"))]
pub fn udisks(_: &str) -> Option<Value> {
    None
}

#[cfg(target_os = "linux")]
fn ensure_plain(name: &str) -> Result<()> {
    ensure!(!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric()), "{name} is not a drive");
    Ok(())
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn in_smartctl_words(drive: &Value, ata: &Value, table: &Value) -> Value {
    let get = |from: &Value, key: &str| from[key]["data"].clone();
    let model = get(drive, "Model");
    let rows = table.as_array().into_iter().flatten().filter_map(|a| {
        let (id, value) = (a[0].as_u64()?, a[6].as_u64()?);
        let old_intel = model.as_str().is_some_and(|m| m.starts_with("INTEL"));
        // It turns raw values into units of its own.
        let raw = match (id, a[7].as_u64()?) {
            (241 | 242, 7) if old_intel => value * 1_000_000 / 512,
            (241 | 242, 7) => sectors(value)?,
            (_, 2) => value / 3_600_000,
            (_, 4) => (value / 1000).saturating_sub(273),
            _ => value,
        };
        let name = a[1].as_str()?.replace('-', "_");
        Some(json!({ "id": id, "name": name, "value": a[3], "worst": a[4], "thresh": a[5],
            "raw": { "value": raw, "string": raw.to_string() } }))
    });
    let rows: Vec<Value> = rows.collect();
    let cycles = rows.iter().find(|r| r["id"] == 12).map(|r| r["raw"]["value"].clone());
    let kelvin = ata["SmartTemperature"]["data"].as_f64().filter(|t| *t > 0.0);
    json!({
        "udisks": true, "read_at": get(ata, "SmartUpdated"),
        "model_name": model, "serial_number": get(drive, "Serial"), "firmware_version": get(drive, "Revision"),
        "smart_status": { "passed": get(ata, "SmartFailing").as_bool().map(|f| !f) },
        "temperature": { "current": kelvin.map(|t| (t - 273.15).round()) },
        "power_on_time": { "hours": get(ata, "SmartPowerOnSeconds").as_u64().map(|s| s / 3600) },
        "power_cycle_count": cycles,
        "self_test": get(ata, "SmartSelftestStatus"),
        "ata_smart_attributes": { "table": rows },
    })
}

/// The service counts written data in blocks of 32 MiB, as one maker did, and rounds that to
/// megabytes. Nearly all drives count sectors; get back to their number.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn sectors(megabytes: u64) -> Option<u64> {
    let forth = |n: u64| (u128::from(n) * 65536 * 512 / 1_000_000) as u64;
    let near = (u128::from(megabytes) * 1_000_000 / (65536 * 512)) as u64;
    (near..=near + 1).find(|n| forth(*n) == megabytes)
}

/// The counters of a drive, sorted by what they tell, and what to worry about.
pub fn life(v: &Value) -> (Vec<Group>, Vec<String>) {
    let data = |b: f64| format_value(Kind::Data, b);
    let count = |n: f64| format!("{n:.0}");
    let block = v["logical_block_size"].as_f64().unwrap_or(512.0);
    let table: Vec<&Value> = v["ata_smart_attributes"]["table"].as_array().into_iter().flatten().collect();
    let raw = |id: u64| table.iter().find(|a| a["id"] == id).and_then(|a| a["raw"]["value"].as_f64());
    let pages = v["ata_device_statistics"]["pages"].as_array().into_iter().flatten();
    let kept: Vec<&Value> = pages.flat_map(|p| p["table"].as_array().into_iter().flatten()).collect();
    let statistic = |name: &str| kept.iter().find(|s| s["name"] == name).and_then(|s| s["value"].as_f64());
    let nvme = &v["nvme_smart_health_information_log"];
    let moved = |ids: &[u64], name: &str, unit: &str, scsi: &str| {
        let attribute = || {
            let a = table.iter().find(|a| ids.contains(&a["id"].as_u64().unwrap_or(0)))?;
            Some(a["raw"]["value"].as_f64()? * unit_of(a["name"].as_str().unwrap_or(""), block)?)
        };
        nvme[unit]
            .as_f64()
            .map(|u| u * 512_000.0)
            .or_else(|| statistic(name).map(|s| s * block))
            .or_else(attribute)
            .or_else(|| {
                Some(v["scsi_error_counter_log"][scsi]["gigabytes_processed"].as_str()?.parse::<f64>().ok()? * 1e9)
            })
            .filter(|b| *b > 0.0)
    };
    let written = moved(&[241, 246], "Logical Sectors Written", "data_units_written", "write");
    let read = moved(&[242], "Logical Sectors Read", "data_units_read", "read");
    let hours = v["power_on_time"]["hours"].as_f64();
    let used = nvme["percentage_used"].as_f64().or_else(|| statistic("Percentage Used Endurance Indicator"));
    let age = hours.map(|h| match h {
        h if h >= 48.0 => format!("{h:.0} hours ({:.0} days)", h / 24.0),
        h => format!("{h:.0} hours"),
    });
    let capacity = v["user_capacity"]["bytes"].as_f64().filter(|c| *c > 0.0);
    let mut groups = Vec::new();
    let mut group = |title: &str, rows: Vec<(&str, Option<String>)>| {
        let rows: Vec<_> =
            rows.into_iter().filter_map(|(k, v)| Some((k.to_string(), v.filter(|v| !v.is_empty())?))).collect();
        if !rows.is_empty() {
            groups.push(Group { title: title.into(), rows });
        }
    };
    group(
        "In its whole life",
        vec![
            ("Written", written.map(data)),
            ("Read", read.map(data)),
            ("Filled completely", written.zip(capacity).map(|(w, c)| format!("{:.0} times", w / c))),
            ("Powered on", age),
            ("Switched on", v["power_cycle_count"].as_f64().map(|n| format!("{n:.0} times"))),
            (
                "Lost power unexpectedly",
                nvme["unsafe_shutdowns"].as_f64().or_else(|| raw(174)).map(|n| format!("{n:.0} times")),
            ),
            ("Written per day in use", written.zip(hours.filter(|h| *h >= 24.0)).map(|(w, h)| data(w / h * 24.0))),
            ("Endurance used", used.map(|p| format!("{p:.0} %"))),
            ("Busy", nvme["controller_busy_time"].as_f64().map(|m| format!("{:.0} hours", m / 60.0))),
        ],
    );
    let mut worries = Vec::new();
    let passed = v["smart_status"]["passed"].as_bool();
    if passed == Some(false) {
        worries.push("The drive itself predicts that it will fail. Back it up now.".to_string());
    }
    let mut bad = |label: &'static str, n: Option<f64>, meaning: &str| {
        // Some makers pack several numbers into one.
        if let Some(n) = n.filter(|n| *n > 0.0 && *n < 1e7) {
            worries.push(format!("{n:.0} {meaning}"));
        }
        (label, n.map(count))
    };
    let mut log = vec![
        ("Its own verdict", passed.map(|p| if p { "passed" } else { "about to fail" }.to_string())),
        bad("Worn-out sectors replaced", raw(5), "worn-out sectors were replaced. Watch whether the number grows."),
        bad("Sectors it cannot read now", raw(197), "sectors cannot be read at the moment."),
        bad("Sectors it could not repair", raw(198), "sectors could not be repaired."),
        bad("Errors it could not correct", raw(187), "errors could not be corrected."),
        bad("Data errors", nvme["media_errors"].as_f64(), "data errors."),
        ("Cable errors", raw(199).map(count)),
    ];
    if let Some((spare, least)) = nvme["available_spare"].as_f64().zip(nvme["available_spare_threshold"].as_f64()) {
        if spare <= least {
            worries.push(format!("Only {spare:.0} % of the spare blocks are left."));
        }
        log.push(("Spare blocks left", Some(format!("{spare:.0} % (it needs {least:.0} %)"))));
    }
    if used.is_some_and(|u| u >= 90.0) {
        worries.push("Its rated write endurance is nearly used up.".into());
    }
    let errors = &v["ata_smart_error_log"];
    let errors = errors["extended"]["count"].as_f64().or_else(|| errors["summary"]["count"].as_f64());
    log.push(("Entries in its error log", errors.or_else(|| nvme["num_err_log_entries"].as_f64()).map(count)));
    let tests = &v["ata_smart_self_test_log"];
    let test = ["extended", "standard"].iter().map(|k| &tests[k]["table"][0]).find(|t| t.is_object());
    let test = test.and_then(|t| {
        let when = t["lifetime_hours"].as_f64().map_or(String::new(), |h| format!(", at {h:.0} hours"));
        Some(format!("{}{when}", t["status"]["string"].as_str()?))
    });
    let short = v["self_test"].as_str().map(|t| t.replace('_', " "));
    log.push(("Last self-test", test.or(short)));
    let heat = &v["temperature"];
    let degrees = |v: &Value| v.as_f64().map(|t| format!("{t:.0} °C"));
    log.push(("Temperature", degrees(&heat["current"])));
    log.push(("Hottest ever", degrees(&heat["lifetime_max"])));
    log.push(("Coldest ever", degrees(&heat["lifetime_min"])));
    log.push(("Time spent too hot", nvme["warning_temp_time"].as_f64().map(|m| format!("{m:.0} minutes"))));
    group("Diagnostics", log);
    let turning = v["rotation_rate"].as_f64().filter(|r| *r > 0.0).map(|r| format!("{r:.0} rpm"));
    group(
        "Made as",
        vec![
            ("Family", word(&v["model_family"])),
            ("Form", word(&v["form_factor"]["name"])),
            ("Speed of rotation", turning),
            ("Standard", word(&v["ata_version"]["string"]).or_else(|| word(&v["nvme_version"]["string"]))),
            ("Connection now", word(&v["interface_speed"]["current"]["string"])),
            ("Connection at best", word(&v["interface_speed"]["max"]["string"])),
        ],
    );
    let all: Vec<(String, Option<String>)> = table
        .iter()
        .filter_map(|a| {
            let name = a["name"].as_str()?.replace(['_', '-'], " ");
            let raw = a["raw"]["string"].as_str().unwrap_or("");
            let limit = a["thresh"].as_u64().filter(|t| *t > 0).map_or(String::new(), |t| format!(", limit {t}"));
            Some((format!("{} {name}", a["id"]), Some(format!("{raw} (health {}{limit})", a["value"]))))
        })
        .collect();
    group("All its counters", all.iter().map(|(k, v)| (k.as_str(), v.clone())).collect());
    (groups, worries)
}

/// Bytes that one step of a counter stands for. Makers use different ones, and smartctl names them.
fn unit_of(name: &str, block: f64) -> Option<f64> {
    let name = name.to_lowercase();
    let units = [
        ("32mib", 33_554_432.0),
        ("gib", 1_073_741_824.0),
        ("gb", 1e9),
        ("mib", 1_048_576.0),
        ("lba", block),
        ("sector", block),
    ];
    units.iter().find(|(n, _)| name.contains(n)).map(|(_, u)| *u)
}

// ---------------------------------------------------------------- with rights

/// What the helper found on one drive.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub path: String,
    pub model: String,
    pub size: u64,
    pub time: u64,
    pub smart: Value,
    pub problem: Option<String>,
    /// By the id of the file system.
    pub file_systems: Vec<(String, FsCheck)>,
}

/// All drives, as far as the rights of this process go.
pub fn reports() -> Result<Vec<Report>> {
    let one = |mut l: Layout| {
        l.parts.iter_mut().for_each(look_at);
        let (smart, problem) = match smart(&l.path) {
            Ok(v) => (v, None),
            Err(e) => (Value::Null, Some(format!("{e:#}"))),
        };
        let file_systems = l.parts.into_iter().filter_map(|p| Some((p.uuid?, p.check))).collect();
        Report { path: l.path, model: l.model, size: l.size, time: now_ms(), smart, problem, file_systems }
    };
    Ok(layouts()?.into_iter().map(one).collect())
}

/// What was read with rights is kept, since nobody types a password each time.
pub struct Book {
    file: PathBuf,
    kept: Mutex<Vec<Report>>,
}

/// All that a page shows of a drive.
#[derive(Debug, Serialize)]
pub struct Drive {
    pub layout: Layout,
    pub life: Vec<Group>,
    pub worries: Vec<String>,
    /// Why there are no counters.
    pub problem: Option<String>,
    /// When the counters were read, if not just now.
    pub read: Option<u64>,
    /// More could be told after a password was given.
    pub more: bool,
}

impl Book {
    pub fn new(data: &Path) -> Self {
        let file = data.join("drives.json");
        let kept = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, kept: Mutex::new(kept) }
    }

    /// The partitions of every drive with the errors of their file systems.
    pub fn file_systems(&self) -> Result<Vec<Layout>> {
        let kept = lock(&self.kept).clone();
        let mut all = layouts()?;
        for p in all.iter_mut().flat_map(|l| &mut l.parts) {
            look_at(p);
            let old = kept.iter().find_map(|r| {
                let (_, c) = r.file_systems.iter().find(|(id, _)| Some(id) == p.uuid.as_ref())?;
                (c.state != FsState::Unknown).then(|| FsCheck { read: Some(r.time), ..c.clone() })
            });
            if p.check.state == FsState::Unknown
                && let Some(old) = old
            {
                p.check = old;
            }
        }
        Ok(all)
    }

    /// Free room of a file system that is not mounted: from what the administrator read, and when.
    pub fn free(&self, uuid: &str) -> Option<(u64, u64)> {
        let kept = lock(&self.kept);
        let mut all = kept.iter().flat_map(|r| r.file_systems.iter().map(move |f| (r.time, f)));
        all.find_map(|(time, (id, c))| (id == uuid).then_some((c.free?, time)))
    }

    pub fn drive(&self, path: &str) -> Result<Drive> {
        let layout = self.file_systems()?.into_iter().find(|l| l.path == path);
        let layout = layout.with_context(|| format!("there is no drive {path}"))?;
        let kept = lock(&self.kept).iter().find(|r| r.model == layout.model && r.size == layout.size).cloned();
        let now = smart(path);
        // The disk service knows less than smartctl with rights.
        let weak = now.as_ref().map_or(true, |v| v["udisks"] == true);
        let old = kept.filter(|r| weak && !r.smart.is_null() && r.smart["udisks"] != true);
        let (value, read, problem) = match (old, now) {
            (Some(r), _) => (r.smart, Some(r.time), None),
            (None, Ok(v)) => {
                let read = v["read_at"].as_u64().map(|s| s * 1000);
                (v, read, None)
            }
            (None, Err(e)) => (Value::Null, None, Some(format!("{e:#}"))),
        };
        let (life, worries) = life(&value);
        let more = weak || layout.parts.iter().any(|p| p.check.state == FsState::Unknown || p.check.read.is_some());
        Ok(Drive { layout, life, worries, problem, read, more })
    }

    /// Read all drives again. `ask` allows a password window on this PC's screen if rights are missing.
    pub fn read_all(&self, ask: bool) -> Result<()> {
        let refused = |r: &Report| {
            let closed = r.file_systems.iter().any(|(_, c)| c.state == FsState::Unknown);
            closed || r.smart.is_null() || r.smart["udisks"] == true
        };
        let mut all = reports()?;
        if all.iter().any(refused) {
            ensure!(ask, "This needs the administrator's password, which can only be asked for at the PC itself.");
            all = with_rights()?;
        }
        for r in &mut all {
            // The data folder is no place for it.
            if let Some(v) = r.smart.as_object_mut() {
                ["serial_number", "wwn", "logical_unit_id"].iter().for_each(|k| drop(v.remove(*k)));
            }
        }
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&self.file, serde_json::to_vec(&all)?).context("could not write drives.json")?;
        *lock(&self.kept) = all;
        Ok(())
    }
}

/// Have the system ask for the password, and read the drives in a helper that has the rights.
fn with_rights() -> Result<Vec<Report>> {
    let program = std::env::current_exe()?;
    let by_hand = format!("From a terminal: sudo {} drives", program.display());
    let done = exec("pkexec", &[&program.to_string_lossy(), "drives", "--json"], None, PATIENCE)
        .with_context(|| format!("the system could not ask for the password. {by_hand}"))?;
    if !done.success {
        bail!("no rights were given, so the drives were not read ({}). {by_hand}", done.stderr.trim());
    }
    serde_json::from_str(&done.stdout).context("the helper gave an unexpected answer")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn partitions_come_with_what_is_inside_them() {
        let v = json!({"blockdevices":[{"name":"sda","kname":"sda","type":"disk","size":1000,"model":"Disk ","pttype":"gpt","children":[
            {"name":"sda2","kname":"sda2","size":"300","start":4096,"fstype":"crypto_LUKS","children":[{"name":"root","kname":"dm-0","size":290,"fstype":"ext4","mountpoints":["/",null]}]},
            {"name":"sda1","kname":"sda1","size":200,"start":2048,"fstype":"vfat","fsver":"FAT32","ro":true,"mountpoints":[null]}]},
            {"name":"sr0","type":"rom","size":5}]});
        let l = &parse(&v)[..];
        assert_eq!((l.len(), l[0].model.as_str(), l[0].table.as_deref()), (1, "Disk", Some("GPT")));
        let p = &l[0].parts;
        assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["sda1", "sda2", "dm-0"]);
        assert_eq!((p[0].start, p[0].fs.as_deref(), p[0].read_only), (Some(2048 * 512), Some("FAT32"), true));
        assert_eq!((p[2].inside.as_deref(), &p[2].mounts[..]), (Some("sda2"), &["/".to_string()][..]));
    }

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn file_systems_tell_their_errors() {
        let state = |b: &[u8], fs: &str, mounted| record(&mut Cursor::new(b), fs, mounted).unwrap().state;
        let mut ext = vec![0; 4096];
        put(&mut ext, 1024 + 0x38, &[0x53, 0xef, 1, 0]);
        assert_eq!(state(&ext, "ext4", false), FsState::Ok);
        put(&mut ext, 1024 + 0x3a, &[0]);
        assert_eq!((state(&ext, "ext4", false), state(&ext, "ext4", true)), (FsState::Dirty, FsState::Ok));
        put(&mut ext, 1024 + 0x194, &[3]);
        put(&mut ext, 1024 + 0x1cc, &[10]);
        let c = record(&mut Cursor::new(&ext), "ext4", true).unwrap();
        assert_eq!((c.state, c.errors, c.last), (FsState::Errors, Some(3), Some(10_000)));

        let mut fat = vec![0; 4096];
        put(&mut fat, 0x0b, &[0, 2, 8, 1, 0]);
        put(&mut fat, 512 + 4, &[0xff, 0xff, 0xff, 0x0f]);
        assert_eq!(state(&fat, "fat32", false), FsState::Ok);
        fat[512 + 7] = 0x07;
        assert_eq!((state(&fat, "vfat", false), state(&fat, "vfat", true)), (FsState::Dirty, FsState::Ok));
        fat[512 + 7] = 0x0b;
        assert_eq!(state(&fat, "vfat", true), FsState::Errors);

        let mut ex = vec![0; 512];
        put(&mut ex, 3, b"EXFAT   ");
        ex[106] = 2;
        assert_eq!(state(&ex, "exfat", false), FsState::Dirty);
        ex[106] = 4;
        assert_eq!(state(&ex, "exfat", true), FsState::Errors);
        // A damaged start must not end in a panic.
        for fs in ["ext4", "ntfs", "exfat", "vfat", "xfs"] {
            assert!(record(&mut Cursor::new(vec![0xffu8; 8192]), fs, false).is_err(), "{fs}");
            assert!(record(&mut Cursor::new(vec![0u8; 100]), fs, false).is_err(), "{fs}");
        }
    }

    #[test]
    fn ntfs_says_whether_it_needs_a_check() {
        let mut b = vec![0; 16384];
        put(&mut b, 3, b"NTFS    ");
        // Sectors of 512 bytes, 8 in a cluster; the table is in cluster 1, with 1 KiB for each file.
        put(&mut b, 0x0b, &[0, 2, 8]);
        b[0x30] = 1;
        b[0x40] = 0xf6;
        let at = 4096 + 3 * 1024;
        put(&mut b, at, b"FILE");
        b[at + 0x14] = 0x38;
        put(&mut b, at + 0x38, &[0x10, 0, 0, 0, 0x20]);
        put(&mut b, at + 0x58, &[0x70, 0, 0, 0, 0x28]);
        b[at + 0x58 + 0x14] = 0x18;
        let state = |b: &[u8]| record(&mut Cursor::new(b), "ntfs", true).unwrap().state;
        assert_eq!(state(&b), FsState::Ok);
        b[at + 0x58 + 0x18 + 10] = 1;
        assert_eq!(state(&b), FsState::Dirty);
    }

    /// The same with file systems that the tools of this PC make.
    #[test]
    #[cfg(target_os = "linux")]
    fn new_file_systems_have_no_errors() {
        let folder = std::env::temp_dir().join(format!("system-monitor-drive-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let tools: [(&str, &[&str], u64); 4] = [
            ("mkfs.ext4", &["-q", "-F"], 16),
            ("mkfs.vfat", &["-F", "32"], 64),
            ("mkfs.vfat", &["-F", "16"], 32),
            ("mkntfs", &["-F", "-Q", "-q"], 16),
        ];
        for (tool, args, size) in tools {
            let file = folder.join("image");
            std::fs::File::create(&file).unwrap().set_len(size << 20).unwrap();
            let mut args = args.to_vec();
            args.push(file.to_str().unwrap());
            let program = format!("/usr/sbin/{tool}");
            let Ok(done) = exec(&program, &args, None, LIMIT) else { continue };
            if done.success {
                let fs = if tool == "mkntfs" { "ntfs" } else { tool.strip_prefix("mkfs.").unwrap() };
                let c = record(&mut std::fs::File::open(&file).unwrap(), fs, false).unwrap();
                assert_eq!(c.state, FsState::Ok, "{tool} {args:?}: {}", c.text);
                // Something in it, and the count of the file system's own program.
                let (big, image) = (folder.join("big"), file.to_str().unwrap());
                std::fs::write(&big, vec![7; 3_000_000]).unwrap();
                let big = big.to_str().unwrap();
                let tell = |p: &str, a: &[&str]| exec(p, a, None, LIMIT).map(|o| o.stdout).unwrap_or_default();
                let after = |t: &str, k: &str| -> Option<u64> {
                    t.lines().find_map(|l| l.trim().strip_prefix(k)?.split_whitespace().next()?.parse().ok())
                };
                let want = match fs {
                    "ext4" => {
                        tell("/usr/sbin/debugfs", &["-w", "-R", &format!("write {big} big"), image]);
                        let t = tell("/usr/sbin/dumpe2fs", &["-h", image]);
                        after(&t, "Free blocks:").zip(after(&t, "Block size:")).map(|(n, s)| n * s)
                    }
                    "ntfs" => {
                        tell("/usr/sbin/ntfscp", &["-q", image, big, "big"]);
                        let t = tell("/usr/bin/ntfsinfo", &["-m", image]);
                        after(&t, "Free Clusters:").zip(after(&t, "Cluster Size:")).map(|(n, s)| n * s)
                    }
                    _ => {
                        let t = tell("/usr/sbin/fsck.vfat", &["-n", "-v", image]);
                        let bytes = t.lines().find(|l| l.contains("bytes per cluster"));
                        let bytes = bytes.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
                        let used = t.lines().last().and_then(|l| {
                            let (a, b) = l.rsplit(' ').nth(1)?.split_once('/')?;
                            Some(b.parse::<u64>().ok()? - a.parse::<u64>().ok()?)
                        });
                        used.zip(bytes).map(|(n, s)| n * s)
                    }
                };
                let free = room(&mut std::fs::File::open(&file).unwrap(), fs, 0).unwrap();
                eprintln!("{fs}: {free:?}, its own program says {want:?}");
                if want.is_some() {
                    assert_eq!(free, want, "{tool} {args:?}");
                }
            }
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn counters_become_bytes_and_worries() {
        let ata = json!({"model_name":"Disk","logical_block_size":512,"user_capacity":{"bytes":1_000_000_000_000u64},
            "smart_status":{"passed":true},"power_on_time":{"hours":1000},
            "ata_smart_attributes":{"table":[{"id":5,"name":"Reallocated_Sector_Ct","value":98,"thresh":10,"raw":{"value":26,"string":"26"}},
                {"id":241,"name":"Total_LBAs_Written","value":99,"thresh":0,"raw":{"value":4_000_000_000u64,"string":"4000000000"}}]}});
        let (groups, worries) = life(&ata);
        let row = |t: &str, k: &str| {
            let g = groups.iter().find(|g| g.title == t)?;
            g.rows.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
        };
        let data = |v| Some(format_value(Kind::Data, v));
        assert_eq!(row("In its whole life", "Written"), data(2.048e12));
        assert_eq!(row("In its whole life", "Filled completely").as_deref(), Some("2 times"));
        assert_eq!(row("In its whole life", "Read"), None);
        assert!(worries.len() == 1 && worries[0].starts_with("26 worn-out"), "{worries:?}");
        assert_eq!(row("All its counters", "5 Reallocated Sector Ct").as_deref(), Some("26 (health 98, limit 10)"));
        let nvme = json!({"nvme_smart_health_information_log":{"data_units_written":2,"data_units_read":4,"percentage_used":95,
            "available_spare":5,"available_spare_threshold":10,"media_errors":0}});
        let (groups, worries) = life(&nvme);
        assert_eq!(groups[0].rows[0].1, format_value(Kind::Data, 1_024_000.0));
        assert_eq!(worries.len(), 2);
        assert_eq!(unit_of("Host_Writes_32MiB", 512.0), Some(33_554_432.0));
        assert!(life(&Value::Null).0.is_empty());
    }

    #[test]
    fn the_disk_service_speaks_as_smartctl() {
        // 170 billion sectors, as the service tells them.
        let megabytes = (170_228_704_998u128 * 65536 * 512 / 1_000_000) as u64;
        assert_eq!(sectors(megabytes), Some(170_228_704_998));
        let d = |v: Value| json!({ "data": v });
        let v = in_smartctl_words(
            &json!({"Model": d(json!("Disk")), "Serial": d(json!("S1"))}),
            &json!({"SmartFailing": d(json!(false)), "SmartTemperature": d(json!(306.15)), "SmartPowerOnSeconds": d(json!(7200))}),
            &json!([
                [9, "power-on-hours", 50, 96, 96, 0, 7_200_000, 2, {}],
                [241, "total-lbas-written", 50, 99, 99, 0, megabytes, 7, {}]
            ]),
        );
        assert_eq!((v["temperature"]["current"].as_f64(), v["power_on_time"]["hours"].as_u64()), (Some(33.0), Some(2)));
        assert_eq!(v["ata_smart_attributes"]["table"][0]["raw"]["value"], 2);
        assert_eq!(life(&v).0[0].rows[0].1, format_value(Kind::Data, 170_228_704_998.0 * 512.0));
    }
}
