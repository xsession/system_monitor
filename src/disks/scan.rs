//! Adds up what every folder on a drive takes. Links are not followed and other
//! drives are left out, so that the total fits what the system calls used.

use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::{Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

use crate::hub::lock;
use crate::util::now_ms;

/// Files from this size on are listed by name; the smaller ones only count.
const LISTED: u64 = 1 << 20;

pub const KINDS: [&str; 9] =
    ["Video", "Pictures", "Audio", "Archives", "Programs", "Documents", "Data and models", "Source code", "Other"];
const OTHER: usize = KINDS.len() - 1;

fn kind_of(name: &str) -> usize {
    let Some((_, end)) = name.rsplit_once('.') else { return OTHER };
    match end.to_ascii_lowercase().as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "m4v" | "mpg" | "mpeg" => 0,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "tif" | "tiff" | "raw" | "cr2" | "nef" | "dng" | "psd"
        | "xcf" | "svg" | "bmp" | "exr" => 1,
        "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" => 2,
        "zip" | "7z" | "rar" | "gz" | "xz" | "bz2" | "zst" | "tar" | "tgz" | "iso" | "img" | "vhd" | "vhdx"
        | "vmdk" | "vdi" | "qcow2" | "snap" | "deb" | "rpm" | "whl" | "jar" | "pack" | "crate" | "dmg" | "cab" => 3,
        "exe" | "dll" | "so" | "msi" | "sys" | "bin" | "a" | "o" | "lib" | "rlib" | "rmeta" | "pyc" | "class"
        | "wasm" | "dylib" | "appimage" | "apk" | "elf" | "obj" | "pdb" => 4,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "epub" | "txt" | "md" | "html"
        | "htm" | "log" => 5,
        "safetensors" | "gguf" | "ggml" | "ckpt" | "pt" | "pth" | "onnx" | "h5" | "npz" | "npy" | "parquet" | "db"
        | "sqlite" | "sqlite3" | "mdb" | "ldb" | "csv" | "json" | "jsonl" | "xml" | "arrow" | "pkl" | "dat" => 6,
        "rs" | "py" | "js" | "ts" | "tsx" | "c" | "h" | "cc" | "cpp" | "hpp" | "java" | "go" | "cs" | "css" | "sh"
        | "php" | "rb" | "kt" | "swift" | "v" | "sv" | "s" | "map" | "toml" | "yml" | "yaml" => 7,
        _ => OTHER,
    }
}

#[derive(Debug, Default, Clone)]
pub struct Folder {
    pub name: Box<str>,
    /// Index of the folder around it. The first folder is its own parent.
    pub parent: u32,
    /// All of these include what is further down.
    pub size: u64,
    pub files: u64,
    /// When the newest file in it changed, in seconds since 1970.
    pub changed: u32,
    pub kinds: [f32; KINDS.len()],
}

impl Folder {
    fn add(&mut self, file: &File) {
        self.size += file.size;
        self.files += 1;
        self.changed = self.changed.max(file.changed);
        self.kinds[file.kind as usize] += file.size as f32;
    }

    /// The kind of file that takes most of it.
    pub fn main_kind(&self) -> usize {
        let best = self.kinds.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1));
        best.filter(|(_, v)| **v > 0.0).map_or(OTHER, |(i, _)| i)
    }
}

#[derive(Debug, Clone)]
pub struct File {
    pub name: Box<str>,
    pub folder: u32,
    pub size: u64,
    pub changed: u32,
    pub kind: u8,
}

/// Every folder of one scan. A parent always comes before its children.
#[derive(Debug, Default)]
pub struct Tree {
    pub root: PathBuf,
    /// When the scan ended, in milliseconds since 1970, and how long it took.
    pub time: u64,
    pub seconds: f64,
    pub folders: Vec<Folder>,
    /// By folder, the biggest first.
    pub files: Vec<File>,
    /// Folders that could not be read: how many, and the first few.
    pub denied: u64,
    pub denied_some: Vec<String>,
    /// Folders left out because another drive is mounted there.
    pub elsewhere: Vec<String>,
    /// Restored from a saved scan, which has only the big folders and no files.
    pub brief: bool,
    pub(super) children: Vec<u32>,
    pub(super) child_range: Vec<(u32, u32)>,
    pub(super) file_range: Vec<(u32, u32)>,
}

impl Tree {
    /// `folders` hold only their own files; this adds up the rest.
    pub fn finish(mut self) -> Self {
        for i in (1..self.folders.len()).rev() {
            let own = self.folders[i].clone();
            let up = &mut self.folders[own.parent as usize];
            up.size += own.size;
            up.files += own.files;
            up.changed = up.changed.max(own.changed);
            up.kinds.iter_mut().zip(own.kinds).for_each(|(a, b)| *a += b);
        }
        self.index()
    }

    /// Prepare the lookups. The folders have their full sizes already.
    pub fn index(mut self) -> Self {
        let folders = &self.folders;
        let mut children: Vec<u32> = (1..folders.len() as u32).collect();
        children.sort_by(|a, b| {
            let (x, y) = (&folders[*a as usize], &folders[*b as usize]);
            x.parent.cmp(&y.parent).then(y.size.cmp(&x.size)).then_with(|| x.name.cmp(&y.name))
        });
        self.files.sort_by(|a, b| a.folder.cmp(&b.folder).then(b.size.cmp(&a.size)));
        self.child_range = ranges(folders.len(), children.iter().map(|c| folders[*c as usize].parent));
        self.file_range = ranges(folders.len(), self.files.iter().map(|f| f.folder));
        self.children = children;
        self
    }

    /// The folders right inside, the biggest first.
    pub fn children(&self, of: u32) -> &[u32] {
        let (from, to) = self.child_range[of as usize];
        &self.children[from as usize..to as usize]
    }

    /// The listed files right inside, the biggest first.
    pub fn files_in(&self, of: u32) -> &[File] {
        let (from, to) = self.file_range[of as usize];
        &self.files[from as usize..to as usize]
    }

    /// Find a folder by its names below the root, joined with "/".
    pub fn find(&self, at: &str) -> Option<u32> {
        at.split('/').filter(|n| !n.is_empty()).try_fold(0, |here, name| {
            self.children(here).iter().copied().find(|c| &*self.folders[*c as usize].name == name)
        })
    }

    /// The same tree with one folder or listed file taken out, or with a newer scan of the
    /// folder in its place. None if there is nothing of that name.
    pub fn changed(&self, at: &str, newer: Option<&Tree>) -> Option<Tree> {
        let (around, name) = at.rsplit_once('/').unwrap_or(("", at));
        let around = self.find(around)?;
        let folder = self.find(at).filter(|f| *f != 0);
        let file = self.files_in(around).iter().find(|f| folder.is_none() && *f.name == *name);
        if folder.is_none() && file.is_none() {
            return None;
        }
        // Folders are added up again at the end, so take them apart first.
        let mut own = self.folders.clone();
        for (i, f) in self.folders.iter().enumerate().skip(1) {
            let up = &mut own[f.parent as usize];
            up.size = up.size.saturating_sub(self.folders[i].size);
            up.files = up.files.saturating_sub(f.files);
            up.kinds.iter_mut().zip(f.kinds).for_each(|(a, b)| *a = (*a - b).max(0.0));
        }
        if let Some(file) = file {
            let up = &mut own[around as usize];
            up.size = up.size.saturating_sub(file.size);
            up.files = up.files.saturating_sub(1);
            let kind = &mut up.kinds[file.kind as usize];
            *kind = (*kind - file.size as f32).max(0.0);
        }
        let mut place = vec![Some(0); own.len()];
        let mut folders: Vec<Folder> = Vec::with_capacity(own.len());
        for (i, mut f) in own.into_iter().enumerate() {
            let parent = place[f.parent as usize].filter(|_| Some(i as u32) != folder || newer.is_some());
            // What was in a folder that is replaced comes from the newer scan.
            let replaced = Some(f.parent) == folder && i != 0;
            let Some(parent) = parent.filter(|_| !replaced) else {
                place[i] = None;
                continue;
            };
            place[i] = Some(folders.len() as u32);
            f.parent = parent;
            folders.push(f);
        }
        let mut files: Vec<File> = Vec::with_capacity(self.files.len());
        for f in &self.files {
            let gone = Some(f.folder) == folder || file.is_some_and(|x| std::ptr::eq(x, f));
            if let Some(folder) = place[f.folder as usize].filter(|_| !gone) {
                files.push(File { folder, ..f.clone() });
            }
        }
        if let (Some(newer), Some(top)) = (newer, folder.and_then(|f| place[f as usize])) {
            let shift = folders.len() as u32 - 1;
            let to = |i: u32| if i == 0 { top } else { i + shift };
            for (i, f) in newer.folders.iter().enumerate() {
                let mut f = f.clone();
                for c in newer.children(i as u32) {
                    let c = &newer.folders[*c as usize];
                    f.size = f.size.saturating_sub(c.size);
                    f.files = f.files.saturating_sub(c.files);
                    f.kinds.iter_mut().zip(c.kinds).for_each(|(a, b)| *a = (*a - b).max(0.0));
                }
                f.parent = to(f.parent);
                if i == 0 {
                    let old = &mut folders[top as usize];
                    *old = Folder { name: old.name.clone(), parent: old.parent, ..f };
                } else {
                    folders.push(f);
                }
            }
            files.extend(newer.files.iter().map(|f| File { folder: to(f.folder), ..f.clone() }));
        }
        let tree = Tree {
            root: self.root.clone(),
            time: self.time,
            seconds: self.seconds,
            folders,
            files,
            denied: self.denied,
            denied_some: self.denied_some.clone(),
            elsewhere: self.elsewhere.clone(),
            brief: self.brief,
            ..Tree::default()
        };
        Some(tree.finish())
    }

    /// The names below the root that lead to a folder, joined with "/".
    pub fn at(&self, mut folder: u32) -> String {
        let mut names = Vec::new();
        while folder != 0 {
            let f = &self.folders[folder as usize];
            names.push(&*f.name);
            folder = f.parent;
        }
        names.reverse();
        names.join("/")
    }

    pub fn path(&self, folder: u32) -> PathBuf {
        self.at(folder).split('/').filter(|n| !n.is_empty()).fold(self.root.clone(), |p, n| p.join(n))
    }

    /// The biggest files anywhere below a folder.
    pub fn biggest(&self, below: u32, count: usize) -> Vec<&File> {
        let mut inside = vec![false; self.folders.len()];
        inside[below as usize] = true;
        for i in below as usize + 1..self.folders.len() {
            inside[i] = inside[self.folders[i].parent as usize];
        }
        let mut list: Vec<&File> = self.files.iter().filter(|f| inside[f.folder as usize]).collect();
        list.sort_by_key(|f| std::cmp::Reverse(f.size));
        list.truncate(count);
        list
    }
}

/// Where the entries of each owner begin and end, for entries sorted by owner.
fn ranges(owners: usize, sorted: impl Iterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut out = vec![(0, 0); owners];
    for (i, owner) in sorted.enumerate() {
        let i = i as u32;
        let r = &mut out[owner as usize];
        *r = if r.1 == 0 { (i, i + 1) } else { (r.0, i + 1) };
    }
    out
}

/// How far a scan is. Shared with whoever shows it.
#[derive(Debug, Default)]
pub struct Progress {
    pub root: PathBuf,
    pub started: u64,
    pub files: AtomicU64,
    pub folders: AtomicU64,
    pub bytes: AtomicU64,
    pub stop: AtomicBool,
}

#[derive(Debug, Serialize)]
pub struct Seen {
    pub root: PathBuf,
    pub started: u64,
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
}

impl Progress {
    pub fn new(root: PathBuf) -> Self {
        Self { root, started: now_ms(), ..Self::default() }
    }

    pub fn seen(&self) -> Seen {
        let get = |n: &AtomicU64| n.load(Relaxed);
        Seen {
            root: self.root.clone(),
            started: self.started,
            files: get(&self.files),
            folders: get(&self.folders),
            bytes: get(&self.bytes),
        }
    }
}

/// Which drive a file is on, and its number there if it has several names.
#[cfg(unix)]
fn place(m: &Metadata) -> (u64, Option<u64>) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), (m.nlink() > 1).then(|| m.ino()))
}

/// Windows tells neither without opening each file. Folders of other drives are
/// links there, and links are not followed.
#[cfg(not(unix))]
fn place(_: &Metadata) -> (u64, Option<u64>) {
    (0, None)
}

/// What a file really takes. A file with holes takes less than its length.
#[cfg(unix)]
pub(super) fn taken(m: &Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::blocks(m) * 512
}

#[cfg(windows)]
pub(super) fn taken(m: &Metadata) -> u64 {
    // A file that OneDrive and the like keep online takes no room here.
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    let online = std::os::windows::fs::MetadataExt::file_attributes(m) & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0;
    if online { 0 } else { m.len() }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn taken(m: &Metadata) -> u64 {
    m.len()
}

fn changed(m: &Metadata) -> u32 {
    let since = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(0))
}

#[derive(Default)]
struct Shared {
    tree: Tree,
    waiting: Vec<(u32, PathBuf)>,
    /// Folders that a thread is reading now; they may lead to more.
    busy: usize,
}

struct Walk<'a> {
    shared: Mutex<Shared>,
    more: Condvar,
    /// Files with several names, by number. They count only once: where the path
    /// comes first, so that they do not move from scan to scan.
    linked: Mutex<HashMap<u64, (PathBuf, File)>>,
    drive: u64,
    progress: &'a Progress,
}

/// Make a path that always reads the same for the same folder.
pub fn tidy(folder: &Path) -> Result<PathBuf> {
    // Windows would answer with a "\\?\" path, which nobody wants to read.
    let full = if cfg!(windows) { std::path::absolute(folder) } else { std::fs::canonicalize(folder) };
    let full = full.with_context(|| format!("could not open {}", folder.display()))?;
    ensure!(full.is_dir(), "{} is not a folder", folder.display());
    Ok(full)
}

/// `gently` lets everything else on the PC go first.
pub fn scan(progress: &Progress, gently: bool) -> Result<Tree> {
    let begin = Instant::now();
    let root = &progress.root;
    let meta = std::fs::metadata(root).with_context(|| format!("could not open {}", root.display()))?;
    let first = std::fs::read_dir(root).with_context(|| format!("could not read {}", root.display()))?;
    drop(first);
    let tree = Tree { root: root.clone(), folders: vec![Folder::default()], ..Tree::default() };
    let walk = Walk {
        shared: Mutex::new(Shared { tree, waiting: vec![(0, root.clone())], busy: 0 }),
        more: Condvar::new(),
        linked: Mutex::default(),
        drive: place(&meta).0,
        progress,
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    let threads = if gently || one_at_a_time(root) { 2 } else { threads.clamp(2, 8) };
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                if gently {
                    stand_back();
                }
                walk.work();
            });
        }
    });
    if progress.stop.load(Relaxed) {
        bail!("the scan was stopped");
    }
    let shared = walk.shared.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut tree = shared.tree;
    for (_, file) in walk.linked.into_inner().unwrap_or_else(|e| e.into_inner()).into_values() {
        tree.folders[file.folder as usize].add(&file);
        if file.size >= LISTED {
            tree.files.push(file);
        }
    }
    let mut tree = tree.finish();
    tree.elsewhere.sort();
    tree.denied_some.sort();
    tree.time = now_ms();
    tree.seconds = begin.elapsed().as_secs_f64();
    Ok(tree)
}

/// Whether a program serves this drive instead of the kernel, as for NTFS with
/// ntfs-3g. It answers one request after the other, so many threads win nothing
/// and only make everything else on the drive wait.
fn one_at_a_time(folder: &Path) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::ffi::OsStrExt;
        const FUSE: i128 = 0x6573_5546;
        let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return false };
        let mut about = std::mem::MaybeUninit::<libc::statfs>::zeroed();
        // SAFETY: the path ends with a zero, and `about` has room for the answer.
        unsafe {
            libc::statfs(path.as_ptr(), about.as_mut_ptr()) == 0 && i128::from(about.assume_init().f_type) == FUSE
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        let _ = folder;
        false
    }
}

/// Use the processor and the drive only when nothing else wants them.
fn stand_back() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: both calls only lower the priority of this thread.
    unsafe {
        const THIS_THREAD: libc::c_int = 1;
        const IDLE: libc::c_int = 3 << 13;
        libc::syscall(libc::SYS_ioprio_set, THIS_THREAD, 0, IDLE);
        libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as libc::id_t, 19);
    }
}

impl Walk<'_> {
    fn work(&self) {
        while let Some((index, path)) = self.next() {
            self.read(index, &path);
        }
    }

    fn next(&self) -> Option<(u32, PathBuf)> {
        let mut s = lock(&self.shared);
        loop {
            if self.progress.stop.load(Relaxed) {
                self.more.notify_all();
                return None;
            }
            if let Some(next) = s.waiting.pop() {
                s.busy += 1;
                return Some(next);
            }
            if s.busy == 0 {
                self.more.notify_all();
                return None;
            }
            s = self.more.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn read(&self, index: u32, path: &Path) {
        let (mut own, mut files, mut inside, mut elsewhere) = (Folder::default(), Vec::new(), Vec::new(), Vec::new());
        let list = std::fs::read_dir(path);
        let denied = list.is_err();
        for entry in list.into_iter().flatten().flatten() {
            // Neither of these follows a link.
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned().into_boxed_str();
            let (drive, number) = place(&meta);
            if meta.is_dir() {
                if drive == self.drive {
                    inside.push((name, entry.path()))
                } else {
                    elsewhere.push(entry.path())
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let (size, changed, kind) = (taken(&meta), changed(&meta), kind_of(&name));
            let file = File { name, folder: index, size, changed, kind: kind as u8 };
            if let Some(number) = number {
                let (path, mut linked) = (entry.path(), lock(&self.linked));
                if linked.get(&number).is_none_or(|(known, _)| path < *known) {
                    linked.insert(number, (path, file));
                }
                continue;
            }
            own.add(&file);
            if size >= LISTED {
                files.push(file);
            }
        }
        self.progress.files.fetch_add(own.files, Relaxed);
        self.progress.bytes.fetch_add(own.size, Relaxed);
        self.progress.folders.fetch_add(1, Relaxed);

        let mut s = lock(&self.shared);
        let here = &mut s.tree.folders[index as usize];
        *here = Folder { name: std::mem::take(&mut here.name), parent: here.parent, ..own };
        s.tree.files.append(&mut files);
        s.tree.elsewhere.extend(elsewhere.iter().map(|p| p.display().to_string()));
        if denied {
            s.tree.denied += 1;
            if s.tree.denied_some.len() < 20 {
                s.tree.denied_some.push(path.display().to_string());
            }
        }
        for (name, path) in inside {
            let child = s.tree.folders.len() as u32;
            s.tree.folders.push(Folder { name, parent: index, ..Folder::default() });
            s.waiting.push((child, path));
        }
        s.busy -= 1;
        drop(s);
        self.more.notify_all();
    }
}

/// The folders of a tree by the index of their parent and their name.
pub fn by_name<'a>(folders: impl Iterator<Item = (u32, &'a str)>) -> HashMap<(u32, &'a str), u32> {
    folders.enumerate().skip(1).map(|(i, key)| (key, i as u32)).collect()
}
