//! What the dashboard may do with a file or folder of a scan: tell more about it, show it in
//! the file manager, open it, and delete it. Only what the user points at and says yes to.

use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use super::scan::taken;

/// Counting what is in a folder may not take longer than this.
const PATIENCE: Duration = Duration::from_secs(3);

/// A file or folder as it is now, not as it was at the scan.
#[derive(Debug, Clone, Serialize)]
pub struct About {
    pub path: PathBuf,
    pub folder: bool,
    /// Changes when something else takes its place, so that nobody deletes what they did not see.
    pub mark: String,
    pub size: u64,
    pub length: u64,
    pub files: u64,
    pub folders: u64,
    /// Counting stopped early: there is more than that.
    pub partly: bool,
    pub changed: Option<u64>,
    pub created: Option<u64>,
    pub read_only: bool,
    pub owner: Option<String>,
    pub rights: Option<String>,
    /// Several names lead to the same file; deleting one of them frees nothing.
    pub names: u64,
    /// It lies in a trash already, so it can only be deleted for good.
    pub in_trash: bool,
    /// Why it may not be deleted.
    pub kept: Option<String>,
    /// Opening it would start a program.
    pub starts: bool,
}

#[derive(Debug, Deserialize)]
pub struct Delete {
    pub root: PathBuf,
    pub at: String,
    /// `mark` of what the user was asked about.
    pub mark: String,
    /// Past the trash.
    #[serde(default)]
    pub forever: bool,
}

/// The path of something below a scanned folder, given by its names joined with "/".
pub fn locate(root: &Path, at: &str) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for name in at.split('/').filter(|n| !n.is_empty()) {
        let mut parts = Path::new(name).components();
        let plain = matches!((parts.next(), parts.next()), (Some(Component::Normal(n)), None) if n == name);
        ensure!(plain, "{name} is not the name of a file or folder");
        path.push(name);
    }
    // The scan follows no links, so none may lead out of the folder here either.
    let around = if path == root { root } else { path.parent().unwrap_or(root) };
    let real = std::fs::canonicalize(around).with_context(|| format!("{} is not there any more", around.display()))?;
    let start = std::fs::canonicalize(root).with_context(|| format!("{} is not there any more", root.display()))?;
    let below = around.strip_prefix(root).unwrap_or(Path::new(""));
    ensure!(real == start.join(below), "a link leads somewhere else from {}", around.display());
    Ok(path)
}

fn meta(path: &Path) -> Result<Metadata> {
    std::fs::symlink_metadata(path).with_context(|| format!("{} is not there any more", path.display()))
}

fn seconds(t: std::io::Result<std::time::SystemTime>) -> Option<u64> {
    t.ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

#[cfg(unix)]
fn mark(m: &Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    // A folder's time changes with everything put into it; its number is enough.
    let time = if m.is_dir() { 0 } else { m.mtime() };
    format!("{}-{}-{time}", m.dev(), m.ino())
}

#[cfg(not(unix))]
fn mark(m: &Metadata) -> String {
    let time = |t: std::io::Result<std::time::SystemTime>| {
        t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
    };
    let changed = if m.is_dir() { 0 } else { time(m.modified()) };
    format!("{}-{changed}-{}", time(m.created()), m.is_dir())
}

#[cfg(unix)]
fn names(m: &Metadata) -> u64 {
    if m.is_file() { std::os::unix::fs::MetadataExt::nlink(m) } else { 1 }
}

#[cfg(not(unix))]
fn names(_: &Metadata) -> u64 {
    1
}

#[cfg(unix)]
fn owner(m: &Metadata) -> (Option<String>, Option<String>) {
    use std::os::unix::fs::MetadataExt;
    let users = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let name = users.lines().find_map(|l| {
        let mut f = l.split(':');
        let name = f.next()?;
        (f.nth(1)?.parse() == Ok(m.uid())).then(|| name.to_string())
    });
    let bits = m.mode();
    let rights: String = (0..9).rev().map(|i| if bits >> i & 1 == 1 { b"xwr"[i % 3] as char } else { '-' }).collect();
    (Some(name.unwrap_or_else(|| m.uid().to_string())), Some(rights))
}

#[cfg(not(unix))]
fn owner(_: &Metadata) -> (Option<String>, Option<String>) {
    (None, None)
}

/// Where other drives, and other things of the system, are mounted.
fn mounts() -> Vec<PathBuf> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Ok(list) = std::fs::read_to_string("/proc/self/mountinfo") {
        // Spaces and the like are written as three octal digits.
        let plain = |s: &str| {
            let (mut out, mut rest) = (String::new(), s);
            while let Some(i) = rest.find('\\') {
                out.push_str(&rest[..i]);
                match rest.get(i + 1..i + 4).and_then(|d| u8::from_str_radix(d, 8).ok()) {
                    Some(c) => {
                        out.push(c as char);
                        rest = &rest[i + 4..];
                    }
                    None => {
                        out.push('\\');
                        rest = &rest[i + 1..];
                    }
                }
            }
            out + rest
        };
        return list.lines().filter_map(|l| l.split(' ').nth(4)).map(|p| plain(p).into()).collect();
    }
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return Vec::new() };
    disks.iter().map(|d| d.mount_point().to_path_buf()).collect()
}

/// Folders that belong to the system, with everything in them.
#[cfg(windows)]
const SYSTEM: [&str; 6] = [
    r"C:\Windows",
    r"C:\Program Files",
    r"C:\Program Files (x86)",
    r"C:\ProgramData",
    r"C:\Recovery",
    r"C:\System Volume Information",
];
#[cfg(target_os = "macos")]
const SYSTEM: [&str; 9] =
    ["/System", "/Library", "/bin", "/sbin", "/usr", "/etc", "/private/etc", "/private/var/db", "/dev"];
#[cfg(not(any(windows, target_os = "macos")))]
const SYSTEM: [&str; 12] =
    ["/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/proc", "/sbin", "/sys", "/usr", "/var/lib"];

/// Why something must not be deleted from here. `own` are the folders and files of this program.
fn kept(path: &Path, own: &[PathBuf]) -> Option<String> {
    // The folder may have been scanned under another name of it.
    let real = match (path.parent().and_then(|p| std::fs::canonicalize(p).ok()), path.file_name()) {
        (Some(p), Some(n)) if !cfg!(windows) => p.join(n),
        _ => path.to_path_buf(),
    };
    if real.parent().is_none() {
        return Some("it is a whole drive".into());
    }
    // Programs the user put there by hand are the user's.
    let local = real.starts_with("/usr/local/") && real != Path::new("/usr/local");
    if !local && let Some(s) = SYSTEM.iter().find(|s| real.starts_with(s) || Path::new(s).starts_with(&real)) {
        return Some(format!("{s} belongs to the system"));
    }
    if let Some(m) = mounts().iter().find(|m| m.starts_with(&real)) {
        return Some(if *m == real {
            "a drive is mounted there".into()
        } else {
            format!("a drive is mounted in it, at {}", m.display())
        });
    }
    if let Some(home) = dirs::home_dir().filter(|h| h.starts_with(&real)) {
        return Some(format!("your home folder {} is in it", home.display()));
    }
    // One level below /home or C:\Users are the homes of the others.
    let homes = dirs::home_dir().and_then(|h| h.parent().map(PathBuf::from)).filter(|h| h.parent().is_some());
    if homes.is_some_and(|h| real.parent() == Some(&h)) && real.is_dir() {
        return Some("it is the home folder of a user".into());
    }
    own.iter().any(|o| o.starts_with(&real)).then(|| "System Monitor itself is in it".into())
}

/// Whether it lies in the trash of the desktop, of a drive, or of Windows.
fn in_trash(path: &Path) -> bool {
    let names: Vec<_> = path.iter().map(|n| n.to_string_lossy()).collect();
    names.windows(3).any(|w| w[0] == "Trash" && w[1] == "files" && !w[2].is_empty())
        || names.windows(3).any(|w| w[0].starts_with(".Trash-") && w[1] == "files" && !w[2].is_empty())
        || names.windows(4).any(|w| w[0] == ".Trash" && w[2] == "files" && !w[3].is_empty())
        || names[..names.len().saturating_sub(1)]
            .iter()
            .any(|n| n.eq_ignore_ascii_case("$recycle.bin") || (cfg!(target_os = "macos") && n == ".Trash"))
}

/// Opening one of these runs it.
fn starts(path: &Path, m: &Metadata) -> bool {
    const RUN: [&str; 26] = [
        "exe", "msi", "bat", "cmd", "com", "scr", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "lnk", "url", "reg",
        "cpl", "jar", "sh", "run", "desktop", "appimage", "app", "command", "pkg", "py",
    ];
    let end = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    #[cfg(unix)]
    let runs = {
        use std::io::Read;
        // Drives of Windows mark every file as a program, so look at how it begins.
        let mut first = [0; 4];
        let mut begins = || std::fs::File::open(path).is_ok_and(|mut f| f.read_exact(&mut first).is_ok());
        m.is_file() && begins() && (first == *b"\x7fELF" || first.starts_with(b"#!"))
    };
    #[cfg(not(unix))]
    let runs = {
        let _ = m;
        false
    };
    runs || RUN.contains(&end.as_str())
}

/// Look at it again: how large it is now, whose it is, and whether it may be deleted.
pub fn about(path: &Path, own: &[PathBuf]) -> Result<About> {
    let m = meta(path)?;
    let (owner, rights) = owner(&m);
    let mut a = About {
        path: path.into(),
        folder: m.is_dir(),
        mark: mark(&m),
        size: taken(&m),
        length: m.len(),
        files: u64::from(!m.is_dir()),
        folders: 0,
        partly: false,
        changed: seconds(m.modified()),
        created: seconds(m.created()),
        read_only: m.permissions().readonly(),
        owner,
        rights,
        names: names(&m),
        in_trash: in_trash(path),
        kept: kept(path, own),
        starts: !m.is_dir() && starts(path, &m),
    };
    if m.is_dir() {
        (a.size, a.length) = (0, 0);
        let begin = Instant::now();
        let mut left = vec![path.to_path_buf()];
        'count: while let Some(folder) = left.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                if begin.elapsed() > PATIENCE {
                    a.partly = true;
                    break 'count;
                }
                // This does not follow a link.
                let Ok(m) = entry.metadata() else { continue };
                if m.is_dir() {
                    a.folders += 1;
                    left.push(entry.path());
                } else {
                    a.files += 1;
                    a.size += taken(&m);
                    a.length += m.len();
                }
            }
        }
    }
    Ok(a)
}

#[cfg(not(target_os = "android"))]
fn to_trash(path: &Path) -> Result<()> {
    trash::delete(path).with_context(|| format!("could not move {} to the trash", path.display()))
}

#[cfg(target_os = "android")]
fn to_trash(_: &Path) -> Result<()> {
    bail!("this system has no trash")
}

/// Delete it, if it is still what the user was asked about.
pub fn delete(path: &Path, mark_then: &str, forever: bool, own: &[PathBuf]) -> Result<()> {
    let m = meta(path)?;
    ensure!(mark(&m) == mark_then, "{} has changed since you were asked; nothing was deleted", path.display());
    if let Some(why) = kept(path, own) {
        bail!("{} cannot be deleted from here: {why}", path.display());
    }
    if !forever {
        ensure!(!in_trash(path), "it is in the trash already");
        return to_trash(path);
    }
    // Neither follows a link; a link goes, and what it leads to stays.
    let gone = if m.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    gone.with_context(|| {
        let partly = m.is_dir() && path.exists();
        format!("could not delete {}{}", path.display(), if partly { "; a part of it may be gone" } else { "" })
    })?;
    // The trash keeps a note of where a file came from.
    if in_trash(path)
        && let (Some(name), Some(files)) = (path.file_name(), path.parent())
        && files.file_name().is_some_and(|n| n == "files")
        && let Some(trash) = files.parent()
    {
        let mut note = name.to_os_string();
        note.push(".trashinfo");
        let _ = std::fs::remove_file(trash.join("info").join(note));
    }
    Ok(())
}

fn start(program: &str, arguments: &[&std::ffi::OsStr]) -> Result<bool> {
    let mut run = Command::new(program);
    run.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(run.status().with_context(|| format!("could not start {program}"))?.success())
}

/// Show it in the file manager, chosen in its folder.
pub fn reveal(path: &Path) -> Result<()> {
    meta(path)?;
    if cfg!(target_os = "macos") {
        ensure!(start("open", &["-R".as_ref(), path.as_os_str()])?, "the Finder did not open");
        return Ok(());
    }
    if cfg!(windows) {
        let mut what = std::ffi::OsString::from("/select,");
        what.push(path);
        // The Explorer reports a failure even when it worked.
        start("explorer.exe", &[&what])?;
        return Ok(());
    }
    let what = format!("array:string:{}", address(path));
    let asked = [
        "--session",
        "--print-reply",
        "--reply-timeout=5000",
        "--dest=org.freedesktop.FileManager1",
        "--type=method_call",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1.ShowItems",
        &what,
        "string:",
    ];
    if start("dbus-send", &asked.map(std::ffi::OsStr::new)).unwrap_or(false) {
        return Ok(());
    }
    // Not every file manager can point at a file; its folder is the next best.
    open::that_detached(path.parent().unwrap_or(path)).context("no file manager could be opened")
}

/// A path as an address. A comma would begin the next one in the request to the file manager.
fn address(path: &Path) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/-_.~".contains(&b);
    let bytes = path.as_os_str().as_encoded_bytes();
    let text: String =
        bytes.iter().map(|b| if plain(*b) { (*b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("file://{text}")
}

/// Open a file with the program the desktop has for it, or a folder in the file manager.
pub fn open(path: &Path) -> Result<()> {
    let m = meta(path)?;
    ensure!(!m.is_symlink(), "it is a link; open what it leads to");
    ensure!(m.is_dir() || !starts(path, &m), "opening it would start a program; do that from the file manager");
    open::that_detached(path).with_context(|| format!("no program could open {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("system-monitor-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in/deep")).unwrap();
        std::fs::write(dir.join("in/a.bin"), vec![7; 5000]).unwrap();
        std::fs::write(dir.join("in/deep/b.txt"), "hello").unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn names_cannot_lead_out_of_the_folder() {
        let dir = place("out");
        assert_eq!(locate(&dir, "in/a.bin").unwrap(), dir.join("in/a.bin"));
        assert_eq!(locate(&dir, "").unwrap(), dir);
        for bad in ["..", "in/../../x", "."] {
            assert!(locate(&dir, bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            let other = place("other");
            std::os::unix::fs::symlink(&other, dir.join("way")).unwrap();
            assert!(locate(&dir, "way/in/a.bin").unwrap_err().to_string().contains("link"));
            // The link itself may go, and takes nothing along.
            let link = locate(&dir, "way").unwrap();
            let seen = about(&link, &[]).unwrap();
            assert!(!seen.folder);
            delete(&link, &seen.mark, true, &[]).unwrap();
            assert!(other.join("in/a.bin").exists() && !dir.join("way").is_symlink());
            std::fs::remove_dir_all(other).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deletes_only_what_was_shown() {
        let dir = place("shown");
        let folder = about(&dir.join("in"), &[]).unwrap();
        assert_eq!((folder.files, folder.folders, folder.length, folder.partly), (2, 1, 5005, false));
        assert_eq!(folder.kept, None);

        let file = dir.join("in/a.bin");
        let old = about(&file, &[]).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::write(dir.join("in/keeps-the-number-busy"), "x").unwrap();
        std::fs::write(&file, "something new").unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(100);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        assert!(delete(&file, &old.mark, true, &[]).unwrap_err().to_string().contains("has changed"));
        assert!(file.exists());

        delete(&dir.join("in"), &folder.mark, true, &[]).unwrap();
        assert!(!dir.join("in").exists());
        assert!(about(&dir.join("in"), &[]).unwrap_err().to_string().contains("not there any more"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_what_the_pc_and_the_user_need() {
        let dir = place("kept");
        let home = dirs::home_dir().unwrap();
        for path in [home.clone(), home.parent().unwrap().to_path_buf(), home.ancestors().last().unwrap().into()] {
            assert!(kept(&path, &[]).is_some(), "{}", path.display());
        }
        let own = [dir.join("in/deep/b.txt")];
        assert!(kept(&dir.join("in"), &own).unwrap().contains("System Monitor"));
        assert!(delete(&dir.join("in"), &about(&dir.join("in"), &own).unwrap().mark, true, &own).is_err());
        assert!(dir.join("in").exists());
        assert_eq!(kept(&dir.join("in/a.bin"), &own), None);
        #[cfg(target_os = "linux")]
        for path in ["/usr/bin/env", "/etc", "/proc/self", "/var", "/dev"] {
            assert!(kept(Path::new(path), &[]).is_some(), "{path}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn knows_a_trash_and_cleans_its_note() {
        let dir = place("bin");
        let bin = dir.join(".Trash-1000");
        std::fs::create_dir_all(bin.join("files")).unwrap();
        std::fs::create_dir_all(bin.join("info")).unwrap();
        std::fs::rename(dir.join("in"), bin.join("files/in")).unwrap();
        std::fs::write(bin.join("info/in.trashinfo"), "[Trash Info]").unwrap();
        assert!(!in_trash(&bin.join("files")) && !in_trash(&dir.join("in")));
        let seen = about(&bin.join("files/in"), &[]).unwrap();
        assert!(seen.in_trash);
        assert!(delete(&bin.join("files/in"), &seen.mark, false, &[]).unwrap_err().to_string().contains("already"));
        delete(&bin.join("files/in"), &seen.mark, true, &[]).unwrap();
        assert!(!bin.join("files/in").exists() && !bin.join("info/in.trashinfo").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn programs_are_not_started() {
        let dir = place("runs");
        std::fs::write(dir.join("tool"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.join("page.desktop"), "x").unwrap();
        for name in ["tool", "page.desktop"] {
            assert!(open(&dir.join(name)).unwrap_err().to_string().contains("start a program"), "{name}");
        }
        assert!(!about(&dir.join("in/deep/b.txt"), &[]).unwrap().starts);
        assert_eq!(address(Path::new("/a b/c,d.txt")), "file:///a%20b/c%2Cd.txt");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
