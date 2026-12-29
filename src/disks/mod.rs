//! What takes the room on the drives, how fast it grows, and whether the drives
//! can still be read everywhere. Only [`files`] changes or deletes a file, when the user asks for it.

pub mod drive;
pub mod files;
pub mod growth;
pub mod parts;
pub mod scan;
pub mod startup;
pub mod stick;
pub mod surface;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::archive::Archive;
use crate::hub::lock;
use crate::util::now_ms;
use growth::{Change, Saved};
use scan::{KINDS, Progress, Tree};

const DAY: u64 = 86_400_000;
/// Rows of one folder; the rest is added up.
const ROWS: usize = 300;

/// A folder that is measured every day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Watched {
    root: PathBuf,
    /// Where its drive was mounted, so that an unplugged drive is not taken for an empty one.
    mount: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct Volume {
    pub mount: PathBuf,
    pub name: String,
    pub total: u64,
    pub used: u64,
    pub free: u64,
    /// Bytes a day on average, over how many days, from the recorded history.
    pub growth: Option<(f64, f64)>,
    /// Days until it is full at that pace.
    pub days_left: Option<f64>,
}

pub struct Disks {
    data: PathBuf,
    /// Whether scans are kept, to compare later ones with.
    keep: bool,
    /// The latest complete scan. Only one, because it can be large.
    tree: Mutex<Option<Arc<Tree>>>,
    running: Mutex<Option<Arc<Progress>>>,
    problem: Mutex<Option<String>>,
    watched: Mutex<Vec<Watched>>,
    pub surface: Arc<surface::Checker>,
    pub book: Arc<drive::Book>,
    pub changer: Arc<parts::Changer>,
    pub starter: Arc<startup::Starter>,
}

impl Disks {
    pub fn new(data: &Path, keep: bool) -> Self {
        let watched = std::fs::read_to_string(data.join("disk-watch.json")).unwrap_or_default();
        Self {
            data: data.into(),
            keep,
            tree: Mutex::default(),
            running: Mutex::default(),
            problem: Mutex::default(),
            watched: Mutex::new(serde_json::from_str(&watched).unwrap_or_default()),
            surface: Arc::new(surface::Checker::new(data)),
            book: Arc::new(drive::Book::new(data)),
            changer: Arc::new(parts::Changer::new(data)),
            starter: Arc::default(),
        }
    }

    pub fn running(&self) -> Option<Arc<Progress>> {
        lock(&self.running).clone()
    }

    /// Begin a scan in the background.
    pub fn start(self: &Arc<Self>, folder: &Path) -> Result<()> {
        let progress = self.begin(scan::tidy(folder)?)?;
        let me = self.clone();
        std::thread::spawn(move || me.carry_out(&progress, false));
        Ok(())
    }

    /// Scan and wait for the result.
    pub fn scan(&self, folder: &Path) -> Result<Arc<Tree>> {
        let progress = self.begin(scan::tidy(folder)?)?;
        self.carry_out(&progress, false);
        let problem = lock(&self.problem).take();
        ensure!(problem.is_none(), "{}", problem.unwrap_or_default());
        lock(&self.tree).clone().context("the scan gave no result")
    }

    pub fn stop(&self) {
        if let Some(p) = self.running() {
            p.stop.store(true, Relaxed);
        }
    }

    fn begin(&self, root: PathBuf) -> Result<Arc<Progress>> {
        let mut running = lock(&self.running);
        ensure!(running.is_none(), "a scan is running already");
        let progress = Arc::new(Progress::new(root));
        *running = Some(progress.clone());
        *lock(&self.problem) = None;
        Ok(progress)
    }

    fn carry_out(&self, progress: &Progress, gently: bool) {
        let result = scan::scan(progress, gently).and_then(|tree| {
            if self.keep {
                Saved::of(&tree).save(&self.data)?;
            }
            let mut held = lock(&self.tree);
            // One made in the background must not take the place of what the user looks at.
            if !gently || held.as_ref().is_some_and(|t| t.root == tree.root) {
                *held = Some(Arc::new(tree));
            }
            Ok(())
        });
        if let Err(e) = result
            && !progress.stop.load(Relaxed)
        {
            *lock(&self.problem) = Some(format!("{e:#}"));
        }
        *lock(&self.running) = None;
    }

    // ------------------------------------------------------------ one file or folder

    /// What must stay for this program to run.
    fn own(&self) -> Vec<PathBuf> {
        let real = |p: PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
        std::env::current_exe().into_iter().chain([self.data.clone()]).map(real).collect()
    }

    /// The path of something in a scan. Nothing outside the scanned folders can be reached this way.
    pub fn path(&self, root: &Path, at: &str) -> Result<PathBuf> {
        self.tree(root)?;
        files::locate(root, at)
    }

    pub fn about(&self, root: &Path, at: &str) -> Result<files::About> {
        files::about(&self.path(root, at)?, &self.own())
    }

    /// Delete it, and take it out of the scan.
    pub fn delete(&self, d: &files::Delete) -> Result<()> {
        ensure!(d.at.split('/').any(|n| !n.is_empty()), "the scanned folder itself cannot be deleted from here");
        let path = self.path(&d.root, &d.at)?;
        let done = files::delete(&path, &d.mark, d.forever, &self.own());
        // Deleting a folder can fail halfway.
        if path.symlink_metadata().is_err() {
            self.put(&d.root, &d.at, None)?;
        } else if d.forever && path.is_dir() {
            let _ = self.measure(&d.root, &d.at);
        }
        done
    }

    /// Scan one folder of a scan again, and put the result into it.
    pub fn measure(&self, root: &Path, at: &str) -> Result<()> {
        let path = self.path(root, at)?;
        ensure!(path.is_dir(), "{} is not a folder", path.display());
        let progress = self.begin(path)?;
        let result = scan::scan(&progress, false);
        *lock(&self.running) = None;
        self.put(root, at, Some(&result?))
    }

    fn put(&self, root: &Path, at: &str, newer: Option<&Tree>) -> Result<()> {
        let at = at.split('/').filter(|n| !n.is_empty()).collect::<Vec<_>>().join("/");
        let tree = self.tree(root)?;
        if let Some(tree) = tree.changed(&at, newer) {
            *lock(&self.tree) = Some(Arc::new(tree));
        }
        Ok(())
    }

    // ------------------------------------------------------------ every day

    /// Measure the chosen folders once a day from now on.
    pub fn keep_watching(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            // Starting up is busy enough.
            let mut pause = Duration::from_secs(300);
            loop {
                std::thread::sleep(pause);
                let Some(me) = me.upgrade() else { return };
                me.measure_due(now_ms());
                pause = Duration::from_secs(600);
            }
        });
    }

    fn measure_due(&self, now: u64) {
        let list = lock(&self.watched).clone();
        for w in list {
            let last = growth::times(&self.data, &w.root).last().copied().unwrap_or(0);
            // A little early, so that the hour does not wander through the day.
            if now.saturating_sub(last) < DAY - DAY / 48 || mount_of(&w.root).as_ref() != Some(&w.mount) {
                continue;
            }
            if let Ok(progress) = self.begin(w.root.clone()) {
                self.carry_out(&progress, true);
            }
        }
    }

    pub fn watch(&self, folder: &Path, on: bool) -> Result<()> {
        ensure!(self.keep, "scans are not kept, because history_days is 0 in the settings");
        let mut list = lock(&self.watched).clone();
        list.retain(|w| w.root != folder);
        if on {
            let root = scan::tidy(folder)?;
            let mount = mount_of(&root).context("the drive of this folder is not known")?;
            list.push(Watched { root, mount });
        }
        std::fs::create_dir_all(&self.data)?;
        std::fs::write(self.data.join("disk-watch.json"), serde_json::to_vec_pretty(&list)?)
            .context("could not save the choice")?;
        *lock(&self.watched) = list;
        Ok(())
    }

    // ------------------------------------------------------------ answers

    /// Drives, scans and checks: all but the folders themselves.
    pub fn state(&self, archive: &Archive) -> Value {
        let watched = lock(&self.watched).clone();
        let mut scans = growth::roots(&self.data);
        if let Some(t) = lock(&self.tree).as_ref() {
            match scans.iter_mut().find(|s| s.root == t.root) {
                // Files may have been deleted from it since it was saved.
                Some(s) if s.time == t.time => s.size = t.folders[0].size,
                Some(_) => {}
                None => scans.push(Saved::of(t).head),
            }
        }
        let scans: Vec<_> = scans
            .into_iter()
            .map(|s| json!({ "root": s.root, "time": s.time, "size": s.size, "daily": watched.iter().any(|w| w.root == s.root) }))
            .collect();
        json!({
            "volumes": volumes(archive),
            "scans": scans,
            "kept": self.keep,
            "kinds": KINDS,
            "running": self.running().map(|p| p.seen()),
            "problem": *lock(&self.problem),
            "surface": self.surface.now(),
        })
    }

    /// The latest scan of a folder: the whole one, or what was saved of it.
    fn tree(&self, root: &Path) -> Result<Arc<Tree>> {
        if let Some(t) = lock(&self.tree).as_ref().filter(|t| t.root == root) {
            return Ok(t.clone());
        }
        let saved = growth::times(&self.data, root).last().and_then(|t| growth::load(&self.data, root, *t));
        Ok(Arc::new(saved.with_context(|| format!("{} was not scanned yet", root.display()))?.tree()))
    }

    /// The scan to compare with: the asked one, or the one closest to a week before.
    fn earlier(&self, tree: &Tree, since: Option<u64>) -> (Vec<u64>, Option<Saved>) {
        let mut times = growth::times(&self.data, &tree.root);
        times.retain(|t| *t < tree.time);
        let week = tree.time.saturating_sub(7 * DAY);
        let pick =
            since.filter(|s| times.contains(s)).or_else(|| times.iter().min_by_key(|t| t.abs_diff(week)).copied());
        let saved = pick.and_then(|t| growth::load(&self.data, &tree.root, t));
        (times, saved)
    }

    /// One folder of a scan: what is in it, what grew, and a map of it.
    pub fn look(&self, root: &Path, at: &str, since: Option<u64>) -> Result<Value> {
        let tree = self.tree(root)?;
        let here = tree.find(at).with_context(|| format!("there is no folder {at} in the last scan"))?;
        let (times, old) = self.earlier(&tree, since);
        let changes = old.as_ref().map(|o| growth::compare(&tree, o));
        let grown = |i: u32| changes.as_ref().map_or(Change::Unknown, |c| c[i as usize]);
        let f = &tree.folders[here as usize];

        let mut rows = Vec::new();
        let (mut seen, mut seen_files) = (0, 0);
        for c in tree.children(here) {
            let x = &tree.folders[*c as usize];
            rows.push((
                x.size,
                json!({
                    "name": x.name, "folder": true, "size": x.size, "files": x.files, "changed": x.changed,
                    "kind": x.main_kind(), "grown": grown(*c).bytes(), "new": matches!(grown(*c), Change::New(_)),
                }),
            ));
            seen += x.size;
            seen_files += x.files;
        }
        for x in tree.files_in(here) {
            rows.push((x.size, json!({ "name": x.name, "size": x.size, "changed": x.changed, "kind": x.kind })));
            seen += x.size;
            seen_files += 1;
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        let more: u64 = rows.iter().skip(ROWS).map(|r| r.0).sum();
        let left_out = rows.len().saturating_sub(ROWS);
        rows.truncate(ROWS);
        let rows: Vec<Value> = rows.into_iter().map(|r| r.1).collect();

        let areas = changes.as_ref().map(|c| growth::areas(&tree, c, usize::MAX)).unwrap_or_default();
        let inside = |mut i: u32| {
            while i > here {
                i = tree.folders[i as usize].parent;
            }
            i == here
        };
        let areas: Vec<_> = areas
            .iter()
            .filter(|a| inside(a.folder))
            .take(25)
            .map(|a| json!({ "at": tree.at(a.folder), "bytes": a.bytes, "size": tree.folders[a.folder as usize].size }))
            .collect();
        let biggest: Vec<_> = tree
            .biggest(here, 50)
            .iter()
            .map(|x| json!({ "name": x.name, "at": tree.at(x.folder), "size": x.size, "changed": x.changed, "kind": x.kind }))
            .collect();
        Ok(json!({
            "root": tree.root, "at": tree.at(here), "path": tree.path(here), "time": tree.time, "seconds": tree.seconds,
            "size": f.size, "files": f.files, "folders": tree.folders.len(), "grown": grown(here).bytes(),
            "brief": tree.brief, "rows": rows,
            "small": { "size": f.size.saturating_sub(seen), "files": f.files.saturating_sub(seen_files) },
            "more": { "size": more, "count": left_out },
            "kinds": f.kinds, "biggest": biggest,
            "map": map(&tree, here, &grown, f.size / 1500, 0),
            "since": old.as_ref().map(|o| o.head.time), "times": times, "areas": areas,
            "denied": { "count": tree.denied, "some": tree.denied_some }, "elsewhere": tree.elsewhere,
        }))
    }

    /// The scan just made, from its top.
    pub fn latest(&self) -> Result<Value> {
        let problem = lock(&self.problem).take();
        ensure!(problem.is_none(), "{}", problem.unwrap_or_default());
        let root = lock(&self.tree).as_ref().map(|t| t.root.clone()).context("there is no scan")?;
        self.look(&root, "", None)
    }

    /// The size of a folder and of the parts that changed most, over all kept scans.
    pub fn trend(&self, root: &Path, at: &str) -> Result<Value> {
        let all: Vec<Saved> =
            growth::times(&self.data, root).iter().filter_map(|t| growth::load(&self.data, root, *t)).collect();
        let tree = self.tree(root)?;
        let here = tree.find(at).context("there is no such folder in the last scan")?;
        let course = |at: &str| all.iter().map(|s| s.size_of(at)).collect::<Vec<_>>();
        let mut parts: Vec<(u64, &str, Vec<Option<u64>>)> = Vec::new();
        for c in tree.children(here).iter().take(40) {
            let name = &*tree.folders[*c as usize].name;
            let sizes = course(&format!("{at}/{name}"));
            let known = || sizes.iter().flatten();
            let moved = known().max().unwrap_or(&0) - known().min().unwrap_or(&0);
            parts.push((moved, name, sizes));
        }
        parts.sort_by_key(|p| std::cmp::Reverse(p.0));
        parts.truncate(6);
        let parts: Vec<_> = parts.into_iter().map(|(_, n, s)| json!({ "name": n, "sizes": s })).collect();
        let times: Vec<u64> = all.iter().map(|s| s.head.time).collect();
        Ok(json!({ "times": times, "sizes": course(at), "parts": parts }))
    }

    /// The same for a language model: short, and with paths that can be asked for again.
    pub fn describe(&self, folder: Option<&Path>) -> Result<Value> {
        use crate::model::{Kind, format_value};
        let size = |v: u64| format_value(Kind::Data, v as f64);
        let sign = |v: i64| format!("{}{}", if v < 0 { "-" } else { "+" }, size(v.unsigned_abs()));
        let date = crate::ai::tools::clock;
        let roots: Vec<PathBuf> = growth::roots(&self.data).into_iter().map(|h| h.root).collect();
        let Some(folder) = folder else {
            return Ok(json!({ "scanned_folders": roots }));
        };
        let root = roots.iter().filter(|r| folder.starts_with(r)).max_by_key(|r| r.as_os_str().len());
        let root = root.with_context(|| {
            let known: Vec<_> = roots.iter().map(|r| r.display().to_string()).collect();
            let known = if known.is_empty() { "nothing yet".into() } else { known.join(", ") };
            format!("{} was not scanned; call again with scan_again. Scanned so far: {known}", folder.display())
        })?;
        let below = folder.strip_prefix(root)?.iter().map(|n| n.to_string_lossy()).collect::<Vec<_>>().join("/");
        let v = self.look(root, &below, None)?;
        let since = v["since"].as_u64();
        let rows = v["rows"].as_array().into_iter().flatten().take(15).map(|r| {
            let grown = r["grown"].as_i64().filter(|g| *g != 0).map(sign);
            json!({ "name": r["name"], "size": size(r["size"].as_u64().unwrap_or(0)), "folder": r["folder"] == true, "grown": grown })
        });
        let areas = v["areas"].as_array().into_iter().flatten().take(10).map(|a| {
            let path = root.join(a["at"].as_str().unwrap_or(""));
            json!({ "folder": path, "change": sign(a["bytes"].as_i64().unwrap_or(0)) })
        });
        Ok(json!({
            "folder": v["path"], "size": size(v["size"].as_u64().unwrap_or(0)), "files": v["files"],
            "scanned": date(v["time"].as_u64().unwrap_or(0)), "biggest_parts": rows.collect::<Vec<_>>(),
            "compared_with": since.map(date), "where_it_changed": areas.collect::<Vec<_>>(),
            "could_not_read": v["denied"]["count"],
        }))
    }
}

/// Nested boxes for the map. What is too small to see is left to the box around it.
fn map(tree: &Tree, folder: u32, grown: &dyn Fn(u32) -> Change, least: u64, depth: u32) -> Vec<Value> {
    let least = least.max(1);
    let mut out = Vec::new();
    for c in tree.children(folder).iter().take_while(|c| tree.folders[**c as usize].size >= least) {
        let f = &tree.folders[*c as usize];
        let mut v = json!({ "n": f.name, "s": f.size, "k": f.main_kind() });
        if let Some(g) = grown(*c).bytes() {
            v["g"] = json!(g);
        }
        // Deeper boxes would have no room left for a name.
        let inside = if depth < 7 { map(tree, *c, grown, least, depth + 1) } else { Vec::new() };
        v["c"] = json!(inside);
        out.push(v);
    }
    for f in tree.files_in(folder).iter().take_while(|f| f.size >= least) {
        out.push(json!({ "n": f.name, "s": f.size, "k": f.kind }));
    }
    out
}

fn mount_of(folder: &Path) -> Option<PathBuf> {
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    let mounts = disks.iter().map(|d| d.mount_point().to_path_buf()).filter(|m| folder.starts_with(m));
    mounts.max_by_key(|m| m.as_os_str().len())
}

/// The mounted drives with their pace of filling up.
pub fn volumes(archive: &Archive) -> Vec<Volume> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return Vec::new() };
    let mut found: HashMap<String, Volume> = HashMap::new();
    for d in disks.iter() {
        let fs = d.file_system().to_string_lossy().to_lowercase();
        let made_up = matches!(fs.as_str(), "squashfs" | "overlay" | "tmpfs" | "efivarfs");
        // The same drive can be mounted several times; the shortest path is the main one.
        let (name, mount) = (d.name().to_string_lossy().into_owned(), d.mount_point().to_path_buf());
        let longer = found.get(&name).is_some_and(|v| v.mount.as_os_str().len() <= mount.as_os_str().len());
        if made_up || d.total_space() == 0 || longer {
            continue;
        }
        let (total, free) = (d.total_space(), d.available_space());
        let used = total.saturating_sub(free);
        found.insert(name.clone(), Volume { mount, name, total, used, free, growth: None, days_left: None });
    }
    let mut out: Vec<Volume> = found.into_values().collect();
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    let ids: Vec<String> = out.iter().map(|v| format!("disk{}/free", v.mount.display())).collect();
    let now = now_ms();
    let past = archive.query(&ids, now.saturating_sub(30 * DAY), now, now, None);
    for (v, id) in out.iter_mut().zip(&ids) {
        let first = past.series.get(id).and_then(|s| past.times.iter().zip(s).find_map(|(t, x)| Some((*t, (*x)?[1]))));
        let Some((time, before)) = first else { continue };
        (v.growth, v.days_left) =
            pace(f64::from(before) - v.free as f64, now.saturating_sub(time) as f64 / DAY as f64, v.free);
    }
    out
}

/// Growth a day over how many days, and in how many days the rest is used up.
fn pace(grown: f64, days: f64, free: u64) -> (Option<(f64, f64)>, Option<f64>) {
    if days < 1.0 {
        return (None, None);
    }
    let a_day = grown / days;
    // A few days say little about the coming months.
    let left = (days >= 7.0 && a_day > 0.0).then(|| free as f64 / a_day).filter(|d| *d < 3650.0);
    (Some((a_day, days)), left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("system-monitor-disks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Windows would canonicalize to a "\\?\" path, which is on no known drive.
        scan::tidy(&dir).unwrap()
    }

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Not zeros, which some file systems do not store.
        std::fs::write(path, (0..bytes).map(|i| (i * 7 + i / 251) as u8).collect::<Vec<_>>()).unwrap();
    }

    const M: usize = 1 << 20;

    #[test]
    fn deleting_and_measuring_keep_the_scan_right() {
        let (dir, data) = (folder("change"), folder("change-data"));
        write(&dir.join("a/film.mkv"), 5 * M);
        write(&dir.join("a/b/song.flac"), 2 * M);
        write(&dir.join("a/b/note.txt"), 3000);
        write(&dir.join("c/deep/model.gguf"), 3 * M);
        let disks = Disks::new(&data, true);
        disks.scan(&dir).unwrap();
        // The changed tree has to say the same as a fresh scan of what is there now.
        let same = |disks: &Disks| {
            let fresh = Disks::new(&data, false).scan(&dir).unwrap();
            let held = disks.tree(&dir).unwrap();
            let folders = |t: &Tree| {
                let mut v: Vec<_> = (0..t.folders.len() as u32)
                    .map(|i| (t.at(i), t.folders[i as usize].size, t.folders[i as usize].files))
                    .collect();
                v.sort();
                v
            };
            let files = |t: &Tree| {
                let mut v: Vec<_> = t.files.iter().map(|f| (t.at(f.folder), f.name.clone(), f.size)).collect();
                v.sort();
                v
            };
            assert_eq!((folders(&held), files(&held)), (folders(&fresh), files(&fresh)));
            let kinds = |t: &Tree| t.folders[0].kinds.iter().map(|k| (k / M as f32).round()).collect::<Vec<_>>();
            assert_eq!(kinds(&held), kinds(&fresh));
        };
        let gone = |at: &str| {
            let mark = disks.about(&dir, at).unwrap().mark;
            disks.delete(&files::Delete { root: dir.clone(), at: at.into(), mark, forever: true })
        };
        gone("a/film.mkv").unwrap();
        same(&disks);
        assert!(gone("").is_err(), "not the scanned folder itself");

        // What others change shows once that folder is measured again.
        write(&dir.join("a/b/new/more.zip"), 4 * M);
        std::fs::remove_file(dir.join("a/b/song.flac")).unwrap();
        disks.measure(&dir, "a/b").unwrap();
        same(&disks);
        disks.measure(&dir, "c").unwrap();
        same(&disks);
        gone("a").unwrap();
        same(&disks);
        let told = disks.state(&Archive::new(&data))["scans"][0]["size"].as_u64().unwrap();
        assert_eq!(told, disks.tree(&dir).unwrap().folders[0].size);

        // Something that vanished by itself cannot be deleted, and says so.
        std::fs::remove_dir_all(dir.join("c")).unwrap();
        assert!(disks.about(&dir, "c").unwrap_err().to_string().contains("not there any more"));
        assert!(disks.about(Path::new("/nowhere"), "c").is_err(), "only scanned folders");

        // After a restart there is only the saved scan; it can be changed too.
        write(&dir.join("d/e.bin"), 2 * M);
        write(&dir.join("f/g.bin"), 2 * M);
        disks.scan(&dir).unwrap();
        let later = Disks::new(&data, true);
        let mark = later.about(&dir, "d").unwrap().mark;
        later.delete(&files::Delete { root: dir.clone(), at: "d".into(), mark, forever: true }).unwrap();
        let v = later.look(&dir, "", None).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().iter().map(|r| &r["name"]).collect::<Vec<_>>(), ["f"]);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_scan_adds_up_and_the_next_one_tells_what_grew() {
        let (dir, data) = (folder("scan"), folder("scan-data"));
        write(&dir.join("a/film.mkv"), 5 * M);
        write(&dir.join("a/b/notes.txt"), 3000);
        write(&dir.join("c/model.gguf"), 2 * M);
        #[cfg(unix)]
        {
            // A second name and a link take nothing.
            std::fs::hard_link(dir.join("a/film.mkv"), dir.join("c/again.mkv")).unwrap();
            std::os::unix::fs::symlink("/", dir.join("everything")).unwrap();
        }
        let disks = Disks::new(&data, true);
        let tree = disks.scan(&dir).unwrap();
        // Blocks are at least 512 bytes, and on some systems far bigger.
        let near = |v: &Value, bytes: usize| {
            let v = v.as_u64().unwrap() as usize;
            assert!((bytes..bytes + M / 4).contains(&v), "{v} is not about {bytes}");
        };
        assert_eq!((tree.folders.len(), tree.folders[0].files), (4, 3));
        let v = disks.look(&dir, "", None).unwrap();
        near(&v["size"], 7 * M + 3000);
        #[cfg(unix)]
        assert!(tree.find("a").is_some_and(|a| tree.files_in(a)[0].size > 0) && tree.biggest(0, 9).len() == 2);
        assert_eq!((&v["since"], v["rows"].as_array().unwrap().len()), (&Value::Null, 2));

        std::thread::sleep(Duration::from_millis(5));
        write(&dir.join("c/new/more.gguf"), 9 * M);
        std::fs::remove_file(dir.join("a/b/notes.txt")).unwrap();
        disks.scan(&dir).unwrap();
        let v = disks.look(&dir, "", None).unwrap();
        assert_eq!(v["since"], json!(tree.time));
        assert_eq!((&v["rows"][0]["name"], &v["rows"][0]["kind"]), (&json!("c"), &json!(6)));
        near(&v["rows"][0]["grown"], 9 * M);
        assert_eq!((v["areas"].as_array().unwrap().len(), &v["areas"][0]["at"]), (1, &json!("c/new")));
        let c = disks.look(&dir, "c", None).unwrap();
        assert_eq!(c["biggest"][0]["at"], "c/new");
        assert_eq!(c["path"], json!(dir.join("c")));
        let t = disks.trend(&dir, "c").unwrap();
        assert_eq!((t["times"].as_array().unwrap().len(), &t["parts"][0]["name"]), (2, &json!("new")));
        assert!(disks.look(&dir, "nowhere", None).is_err());

        // After a restart, the big folders are still known.
        let again = Disks::new(&data, true);
        let v = again.look(&dir, "c", None).unwrap();
        assert_eq!((&v["brief"], &v["rows"][0]["name"]), (&json!(true), &json!("new")));
        let told = again.describe(Some(&dir.join("c"))).unwrap();
        assert_eq!(told["biggest_parts"][0]["name"], "new");
        assert!(again.describe(Some(Path::new("/nowhere"))).unwrap_err().to_string().contains("scan_again"));
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(data));
    }

    #[test]
    fn a_folder_is_measured_once_a_day_while_its_drive_is_there() {
        let (dir, data) = (folder("daily"), folder("daily-data"));
        write(&dir.join("x"), 100);
        let disks = Disks::new(&data, true);
        disks.watch(&dir, true).unwrap();
        let count = || growth::times(&data, &dir).len();
        let now = now_ms();
        disks.measure_due(now);
        assert_eq!(count(), 1);
        disks.measure_due(now + DAY / 2);
        assert_eq!(count(), 1);
        // Scans are kept by the millisecond, and a fast PC does two in one.
        std::thread::sleep(Duration::from_millis(5));
        disks.measure_due(now + 2 * DAY);
        assert_eq!(count(), 2);
        // The choice outlives a restart. Another drive in that place is not measured.
        let again = Disks::new(&data, true);
        assert_eq!(lock(&again.watched).len(), 1);
        lock(&again.watched)[0].mount = PathBuf::from("/media/unplugged");
        again.measure_due(now + 9 * DAY);
        assert_eq!(count(), 2);
        again.watch(&dir, false).unwrap();
        assert!(lock(&again.watched).is_empty());
        assert!(Disks::new(&data, false).watch(&dir, true).is_err());
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(data));
    }

    #[test]
    fn pace_needs_time() {
        let g = 1e9;
        assert_eq!(pace(5.0 * g, 0.5, 100), (None, None));
        assert_eq!(pace(6.0 * g, 3.0, 100), (Some((2.0 * g, 3.0)), None));
        assert_eq!(pace(20.0 * g, 10.0, 60_000_000_000), (Some((2.0 * g, 10.0)), Some(30.0)));
        assert_eq!(pace(-g, 10.0, 100).1, None);
    }
}
