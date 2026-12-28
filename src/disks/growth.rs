//! Keeps the size of the big folders after each scan, and says what grew since.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::scan::{Folder, Tree, by_name};

/// How many folders are kept of a scan: the biggest ones.
const KEPT: usize = 5000;
const DAY: u64 = 86_400_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Head {
    pub root: PathBuf,
    pub time: u64,
    pub size: u64,
    pub files: u64,
    /// Folders smaller than this were left out.
    pub floor: u64,
}

/// The index of the parent, size, files and name. A parent comes first.
type Entry = (u32, u64, u64, String);

#[derive(Debug, Clone, Default)]
pub struct Saved {
    pub head: Head,
    folders: Vec<Entry>,
}

/// File names must stay the same over years, so this is spelled out here.
fn key(root: &Path) -> String {
    let hash = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    format!("{:016x}", root.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325, hash))
}

fn folder(data: &Path) -> PathBuf {
    data.join("disk-usage")
}

/// The saved scans of a folder, the oldest first.
fn files(data: &Path, root: &Path) -> BTreeMap<u64, PathBuf> {
    let key = key(root);
    let list = std::fs::read_dir(folder(data)).into_iter().flatten().flatten().map(|e| e.path());
    list.filter_map(|p| Some((time_of(&p, &key)?, p))).collect()
}

fn time_of(path: &Path, key: &str) -> Option<u64> {
    path.file_name()?.to_str()?.strip_prefix(key)?.strip_prefix('-')?.strip_suffix(".json")?.parse().ok()
}

fn read_head(path: &Path) -> Option<Head> {
    let mut line = String::new();
    BufReader::new(std::fs::File::open(path).ok()?).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// The latest saved scan of every folder that was ever scanned.
pub fn roots(data: &Path) -> Vec<Head> {
    let mut latest: BTreeMap<String, (u64, PathBuf)> = BTreeMap::new();
    for path in std::fs::read_dir(folder(data)).into_iter().flatten().flatten().map(|e| e.path()) {
        let Some((key, _)) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.split_once('-')) else {
            continue;
        };
        let Some(time) = time_of(&path, key) else { continue };
        let best = latest.entry(key.to_string()).or_default();
        if time > best.0 {
            *best = (time, path);
        }
    }
    let mut out: Vec<Head> = latest.values().filter_map(|(_, p)| read_head(p)).collect();
    out.sort_by(|a, b| a.root.cmp(&b.root));
    out
}

pub fn times(data: &Path, root: &Path) -> Vec<u64> {
    files(data, root).into_keys().collect()
}

pub fn load(data: &Path, root: &Path, time: u64) -> Option<Saved> {
    let text = std::fs::read_to_string(files(data, root).get(&time)?).ok()?;
    let (head, folders) = text.split_once('\n')?;
    let saved = Saved { head: serde_json::from_str(head).ok()?, folders: serde_json::from_str(folders).ok()? };
    // Everything below relies on this order.
    let sound = saved.folders.iter().enumerate().all(|(i, f)| f.0 as usize <= i.saturating_sub(1));
    (sound && !saved.folders.is_empty()).then_some(saved)
}

impl Saved {
    pub fn of(tree: &Tree) -> Self {
        let mut order: Vec<u32> = (0..tree.folders.len() as u32).collect();
        // No folder is bigger than the one around it, so parents stay ahead.
        order.sort_by_key(|i| (std::cmp::Reverse(tree.folders[*i as usize].size), *i));
        let floor = order.get(KEPT).map_or(0, |i| tree.folders[*i as usize].size);
        order.truncate(KEPT);
        let mut place = vec![0u32; tree.folders.len()];
        order.iter().enumerate().for_each(|(new, old)| place[*old as usize] = new as u32);
        let entry = |i: &u32| {
            let f = &tree.folders[*i as usize];
            (place[f.parent as usize], f.size, f.files, f.name.to_string())
        };
        let all = &tree.folders[0];
        let head = Head { root: tree.root.clone(), time: tree.time, size: all.size, files: all.files, floor };
        Self { head, folders: order.iter().map(entry).collect() }
    }

    pub fn save(&self, data: &Path) -> Result<()> {
        let dir = folder(data);
        std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        let path = dir.join(format!("{}-{}.json", key(&self.head.root), self.head.time));
        // Never leave half a file under the final name.
        let draft = path.with_extension("tmp");
        let mut file = std::fs::File::create(&draft).context("could not save the scan")?;
        writeln!(file, "{}", serde_json::to_string(&self.head)?)?;
        file.write_all(&serde_json::to_vec(&self.folders)?)?;
        drop(file);
        std::fs::rename(&draft, &path).context("could not save the scan")?;
        let files = files(data, &self.head.root);
        for time in surplus(&files.keys().copied().collect::<Vec<_>>(), self.head.time) {
            let _ = std::fs::remove_file(&files[&time]);
        }
        Ok(())
    }

    /// A tree with only the big folders, for looking at it after a restart.
    pub fn tree(&self) -> Tree {
        let folder = |(parent, size, files, name): &Entry| Folder {
            name: name.as_str().into(),
            parent: *parent,
            size: *size,
            files: *files,
            ..Folder::default()
        };
        let folders = self.folders.iter().map(folder).collect();
        Tree { root: self.head.root.clone(), time: self.head.time, folders, brief: true, ..Tree::default() }.index()
    }

    /// The size of a folder then, by its names below the root.
    pub fn size_of(&self, at: &str) -> Option<u64> {
        let find = |here: usize, name: &str| {
            let inside = |(i, f): &(usize, &Entry)| *i > 0 && f.0 as usize == here && f.3 == name;
            self.folders.iter().enumerate().find(inside).map(|(i, _)| i)
        };
        let index = at.split('/').filter(|n| !n.is_empty()).try_fold(0, find)?;
        Some(self.folders[index].1)
    }
}

/// Which saved scans to drop: all of the last two days stay, then one a day,
/// after a month one a week, and nothing beyond two years.
fn surplus(times: &[u64], now: u64) -> Vec<u64> {
    let mut slots = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    // The oldest of a slot stays, so that what it is compared with never moves.
    for t in times {
        let slot = match now.saturating_sub(*t) / DAY {
            0..2 => (0, *t),
            2..31 => (1, t / DAY),
            31..730 => (2, t / (7 * DAY)),
            _ => {
                out.push(*t);
                continue;
            }
        };
        if !slots.insert(slot) {
            out.push(*t);
        }
    }
    out
}

/// A folder's size against an earlier scan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    By(i64),
    /// It was not there, or too small to be kept.
    New(u64),
    /// Too small to tell.
    Unknown,
}

impl Change {
    pub fn bytes(self) -> Option<i64> {
        match self {
            Change::By(n) => Some(n),
            Change::New(n) => Some(n as i64),
            Change::Unknown => None,
        }
    }
}

/// How each folder of the tree changed.
pub fn compare(tree: &Tree, old: &Saved) -> Vec<Change> {
    let before = by_name(old.folders.iter().map(|f| (f.0, f.3.as_str())));
    let mut then: Vec<Option<u32>> = vec![None; tree.folders.len()];
    let mut out = Vec::with_capacity(tree.folders.len());
    for (i, f) in tree.folders.iter().enumerate() {
        then[i] =
            if i == 0 { Some(0) } else { then[f.parent as usize].and_then(|p| before.get(&(p, &*f.name)).copied()) };
        out.push(match then[i] {
            Some(b) => Change::By(f.size as i64 - old.folders[b as usize].1 as i64),
            None if f.size > old.head.floor => Change::New(f.size),
            None => Change::Unknown,
        });
    }
    out
}

/// A place that grew or shrank, without the places in it that are listed too.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub folder: u32,
    pub bytes: i64,
}

/// Where the change happened. The areas do not overlap, so together with what
/// is too small to list they add up to the change of the whole.
pub fn areas(tree: &Tree, changes: &[Change], count: usize) -> Vec<Area> {
    let parent = |i: usize| tree.folders[i].parent as usize;
    let by = |i: usize| changes[i].bytes();
    let mut inside = vec![0i64; changes.len()];
    for i in (1..changes.len()).rev() {
        inside[parent(i)] += by(i).unwrap_or(0);
    }
    let own = |i: usize| by(i).map_or(0, |b| b - inside[i]);
    let all: u64 = (0..changes.len()).map(|i| own(i).unsigned_abs()).sum();
    let least = (all / 50).max(1 << 20) as i64;
    let mut told = vec![0i64; changes.len()];
    let mut out = Vec::new();
    for i in (0..changes.len()).rev() {
        if let Some(b) = by(i).filter(|b| (b - told[i]).abs() >= least) {
            out.push(Area { folder: i as u32, bytes: b - told[i] });
            told[i] = b;
        }
        if i > 0 {
            told[parent(i)] += told[i];
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.bytes.unsigned_abs()));
    out.truncate(count);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders as (index of the parent, name, bytes of its own files).
    fn tree(time: u64, folders: &[(u32, &str, u64)]) -> Tree {
        let folder = |(parent, name, size): &(u32, &str, u64)| Folder {
            name: (*name).into(),
            parent: *parent,
            size: *size,
            files: 1,
            ..Folder::default()
        };
        let folders = folders.iter().map(folder).collect();
        Tree { root: PathBuf::from("/data"), time, folders, ..Tree::default() }.finish()
    }

    const M: u64 = 1 << 20;

    #[test]
    fn growth_is_told_where_it_happened() {
        let old =
            tree(1, &[(0, "", 0), (0, "home", 5 * M), (1, "video", 100 * M), (1, "gone", 40 * M), (0, "var", 9 * M)]);
        let new = tree(
            2,
            &[
                (0, "", 0),
                (0, "var", 9 * M),
                (0, "home", 5 * M),
                (2, "video", 400 * M),
                (2, "models", 90 * M),
                (4, "x", 5),
            ],
        );
        let changes = compare(&new, &Saved::of(&old));
        let at = |p: &str| changes[new.find(p).unwrap() as usize];
        assert_eq!(at("home/video"), Change::By(300 * M as i64));
        assert_eq!(at("home/models"), Change::New(90 * M + 5));
        assert_eq!(at("var"), Change::By(0));
        assert_eq!(at("home"), Change::By(350 * M as i64 + 5));
        let areas = areas(&new, &changes, 10);
        let told: Vec<_> = areas.iter().map(|a| (new.at(a.folder), a.bytes)).collect();
        let m = M as i64;
        // What was deleted shows in the folder that held it.
        assert_eq!(
            told,
            [("home/video".into(), 300 * m), ("home/models".into(), 90 * m + 5), ("home".into(), -40 * m)]
        );
        assert_eq!(told.iter().map(|t| t.1).sum::<i64>(), at("").bytes().unwrap());
    }

    #[test]
    fn saved_scans_come_back() {
        let dir = std::env::temp_dir().join(format!("system-monitor-growth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let t = tree(5 * DAY, &[(0, "", 0), (0, "a b", 3 * M), (1, "line\nbreak", 7 * M)]);
        Saved::of(&t).save(&dir).unwrap();
        assert_eq!(times(&dir, Path::new("/data")), [5 * DAY]);
        assert!(times(&dir, Path::new("/other")).is_empty());
        assert_eq!(roots(&dir)[0].size, 10 * M);
        let back = load(&dir, Path::new("/data"), 5 * DAY).unwrap();
        assert_eq!(
            (back.size_of("a b"), back.size_of("a b/line\nbreak"), back.size_of("b")),
            (Some(10 * M), Some(7 * M), None)
        );
        let brief = back.tree();
        assert!(brief.brief && brief.find("a b/line\nbreak").is_some());
        // A damaged file is left alone rather than believed.
        let file = files(&dir, Path::new("/data")).remove(&(5 * DAY)).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("[[0,", "[[7,")).unwrap();
        assert!(load(&dir, Path::new("/data"), 5 * DAY).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_so_many_are_kept() {
        let now = 1000 * DAY;
        let hourly: Vec<u64> = (0..24 * 1000).map(|h| h * DAY / 24).chain([now]).collect();
        let gone = surplus(&hourly, now);
        let left = hourly.len() - gone.len();
        assert!((150..200).contains(&left), "{left}");
        assert!(!gone.contains(&now));
        assert!(gone.contains(&0));
    }
}
