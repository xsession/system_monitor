//! Sticks that a PC starts from: an image is written as it is, or the files of an installation
//! disc of Windows are put on a stick that UEFI understands.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::util::{exec, read};

const SHORT: Duration = Duration::from_secs(90);
/// FAT32 holds no file of 4 GiB or more.
const FAT_MOST: u64 = u32::MAX as u64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// As its contents ask for.
    #[default]
    Auto,
    /// Byte by byte.
    Image,
    /// The files, onto a new file system.
    Files,
}

/// What the setup of Windows is told, so that it does not ask or refuse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Windows {
    /// Install without TPM, Secure Boot and 4 GB of memory.
    pub any_pc: bool,
    /// Allow an account of this PC only.
    pub local_account: bool,
    /// Answer the questions about sending data with no.
    pub no_tracking: bool,
}

impl Windows {
    fn asks(&self) -> bool {
        *self != Self::default()
    }
    /// The answer file that the setup looks for on the stick.
    fn answers(&self) -> String {
        const PART: &str = r#"processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS""#;
        let run = |all: &[String]| {
            let one = |(i, c): (usize, &String)| {
                format!(
                    "<RunSynchronousCommand wcm:action=\"add\"><Order>{}</Order><Path>{c}</Path></RunSynchronousCommand>",
                    i + 1
                )
            };
            all.iter().enumerate().map(one).collect::<String>()
        };
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<unattend xmlns=\"urn:schemas-microsoft-com:unattend\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">\n",
        );
        if self.any_pc {
            let keys = ["BypassTPMCheck", "BypassSecureBootCheck", "BypassRAMCheck"];
            let all = keys.map(|k| format!(r"reg add HKLM\SYSTEM\Setup\LabConfig /v {k} /t REG_DWORD /d 1 /f"));
            out += &format!(
                "<settings pass=\"windowsPE\"><component name=\"Microsoft-Windows-Setup\" {PART}><UserData><ProductKey><Key/></ProductKey></UserData><RunSynchronous>{}</RunSynchronous></component></settings>\n",
                run(&all)
            );
        }
        if self.local_account {
            let all =
                [r"reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\OOBE /v BypassNRO /t REG_DWORD /d 1 /f"
                    .to_string()];
            out += &format!(
                "<settings pass=\"specialize\"><component name=\"Microsoft-Windows-Deployment\" {PART}><RunSynchronous>{}</RunSynchronous></component></settings>\n",
                run(&all)
            );
        }
        if self.no_tracking {
            out += &format!(
                "<settings pass=\"oobeSystem\"><component name=\"Microsoft-Windows-Shell-Setup\" {PART}><OOBE><ProtectYourPC>3</ProtectYourPC></OOBE></component></settings>\n"
            );
        }
        out + "</unattend>\n"
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Image {
    pub path: String,
    pub size: u64,
    pub label: Option<String>,
    /// It has a boot sector, so it starts when it is written byte by byte.
    pub hybrid: bool,
    /// It is a disc image, whose files can be read.
    pub disc: bool,
    /// The program that unpacks it.
    pub packed: Option<&'static str>,
}

impl Image {
    /// How it is best put on a stick.
    pub fn how(&self, asked: How) -> Result<How> {
        match asked {
            How::Auto if self.hybrid || self.packed.is_some() => Ok(How::Image),
            How::Auto if self.disc => Ok(How::Files),
            How::Auto => {
                bail!("nothing in this file tells that a PC can start from it. Choose “byte by byte” if you are sure")
            }
            How::Files => {
                ensure!(self.disc, "only the files of a disc image (.iso) can be copied");
                Ok(How::Files)
            }
            How::Image => Ok(How::Image),
        }
    }
}

/// Look at an image before anything is done with it.
pub fn inspect(path: &str) -> Result<Image> {
    ensure!(Path::new(path).is_absolute(), "give the whole path of the image");
    let about = fs::metadata(path).with_context(|| format!("cannot open {path}"))?;
    ensure!(about.is_file() && about.len() >= 512, "{path} is no image");
    let mut f = File::open(path).with_context(|| format!("cannot read {path}"))?;
    let mut head = vec![0; 40 * 1024];
    let mut have = 0;
    while have < head.len() {
        match f.read(&mut head[have..])? {
            0 => break,
            n => have += n,
        }
    }
    let packed = match &head[..6] {
        [0xfd, b'7', b'z', b'X', b'Z', 0] => Some("xz"),
        [0x1f, 0x8b, ..] => Some("gzip"),
        [b'B', b'Z', b'h', ..] => Some("bzip2"),
        [0x28, 0xb5, 0x2f, 0xfd, ..] => Some("zstd"),
        _ => None,
    };
    ensure!(&head[..4] != b"PK\x03\x04", "unpack the .zip first and choose the image in it");
    // The volume descriptor of ISO 9660, or the first of UDF.
    let at = 16 * 2048;
    let iso = have > at + 6 && &head[at + 1..at + 6] == b"CD001";
    let udf = have > at + 6 && &head[at + 1..at + 6] == b"BEA01";
    let label = iso.then(|| String::from_utf8_lossy(&head[at + 40..at + 72]).trim_matches([' ', '\0']).to_string());
    // A table with at least one partition: some discs have the mark only.
    let table = head[510..512] == [0x55, 0xaa] && (0..4).any(|n| head[446 + n * 16 + 4] != 0);
    Ok(Image {
        path: path.into(),
        size: about.len(),
        label: label.filter(|l| !l.is_empty()),
        hybrid: table && packed.is_none(),
        disc: iso || udf,
        packed,
    })
}

#[derive(Debug, Serialize)]
pub struct Shelf {
    pub path: PathBuf,
    pub above: Option<PathBuf>,
    pub folders: Vec<String>,
    pub images: Vec<(String, u64)>,
}

/// What a folder holds that can be put on a stick. Without a folder, where downloads go.
pub fn browse(folder: &str) -> Result<Shelf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
    let path = if folder.is_empty() {
        let own = exec("xdg-user-dir", &["DOWNLOAD"], None, SHORT).ok().map(|d| PathBuf::from(d.stdout.trim()));
        own.filter(|p| p.is_absolute() && p.is_dir()).unwrap_or(home)
    } else {
        folder.into()
    };
    ensure!(path.is_absolute(), "give the whole path of the folder");
    let (mut folders, mut images) = (Vec::new(), Vec::new());
    for e in fs::read_dir(&path).with_context(|| format!("cannot open {}", path.display()))?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(about) = fs::metadata(e.path()) else { continue };
        let low = name.to_lowercase();
        let packed = [".xz", ".gz", ".bz2", ".zst"].iter().find_map(|x| low.strip_suffix(x)).unwrap_or(&low);
        if name.starts_with('.') {
        } else if about.is_dir() {
            folders.push(name);
        } else if [".iso", ".img", ".raw", ".wic", ".bin", ".dd"].iter().any(|x| packed.ends_with(x)) {
            images.push((name, about.len()));
        }
    }
    folders.sort_by_key(|n| n.to_lowercase());
    images.sort_by_key(|(n, _)| n.to_lowercase());
    Ok(Shelf { above: path.parent().map(Into::into), path, folders, images })
}

/// Whoever asked for the rights must be able to read the file without them.
#[cfg(unix)]
pub fn may_read(path: &str) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let Some(who) = std::env::var("PKEXEC_UID").ok().and_then(|u| u.parse::<u32>().ok()) else { return Ok(()) };
    let about = fs::metadata(path)?;
    ensure!(about.uid() == who || about.mode() & 0o004 != 0, "you may not read {path} yourself");
    Ok(())
}
#[cfg(not(unix))]
pub fn may_read(_: &str) -> Result<()> {
    Ok(())
}

/// Whether a drive is a stick or a card. `size` keeps out programmers and phones that show a tiny drive.
pub fn is_stick(name: &str) -> bool {
    let dir = Path::new("/sys/block").join(name);
    let usb = fs::canonicalize(&dir).is_ok_and(|p| p.to_string_lossy().contains("/usb"));
    let card = name.starts_with("mmcblk") && read(dir.join("device/type")).as_deref() == Some("SD");
    let removable = read(dir.join("removable")).as_deref() == Some("1");
    let size = read(dir.join("size")).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) * 512;
    (usb && removable || card) && size >= 100 << 20
}

/// The bytes of an image, unpacked if needed.
pub enum Source {
    Plain(File, u64),
    Unpacked(Child),
}
impl Source {
    pub fn open(image: &Image) -> Result<Self> {
        let Some(program) = image.packed else { return Ok(Self::Plain(File::open(&image.path)?, image.size)) };
        let child = Command::new(program)
            .args(["-dc", "--", &image.path])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        Ok(Self::Unpacked(child.with_context(|| format!("{program} is not installed, which unpacks this image"))?))
    }
    /// How much there is, if that is known before.
    pub fn size(&self) -> Option<u64> {
        if let Self::Plain(_, n) = self { Some(*n) } else { None }
    }
    /// Fill the buffer; less than that only at the end.
    pub fn fill(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let mut have = 0;
        while have < buffer.len() {
            let n = match self {
                Self::Plain(f, _) => f.read(&mut buffer[have..])?,
                Self::Unpacked(c) => c.stdout.as_mut().context("no output")?.read(&mut buffer[have..])?,
            };
            if n == 0 {
                if let Self::Unpacked(c) = self {
                    ensure!(c.wait()?.success(), "the image is damaged: it cannot be unpacked to its end");
                }
                break;
            }
            have += n;
        }
        Ok(have)
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        if let Self::Unpacked(c) = self {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

// ---------------------------------------------------------------- file systems that are open for a while

/// Something mounted, until it is dropped.
pub struct Mounted {
    pub dir: PathBuf,
    node: String,
    /// The loop device was made for it, by the disk service of the desktop.
    looped: bool,
    root: bool,
}

fn service(args: &[&str]) -> Result<String> {
    let mut all = args.to_vec();
    all.push("--no-user-interaction");
    // Programs of the desktop look into everything new, and then it is busy for a moment.
    let mut last = String::new();
    for _ in 0..40 {
        let done = exec("udisksctl", &all, None, SHORT)?;
        if done.success {
            return Ok(done.stdout.trim().to_string());
        }
        last = done.stderr.trim().to_string();
        if !last.contains("busy") {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    bail!("{last}")
}

/// Is this process the administrator?
pub fn root() -> bool {
    read("/proc/self/status").is_some_and(|s| s.lines().any(|l| l.split_whitespace().take(3).eq(["Uid:", "0", "0"])))
}

impl Mounted {
    /// A partition of a drive, which takes the administrator.
    pub fn node(node: &str) -> Result<Self> {
        let dir = Self::folder()?;
        let m = Self { dir, node: node.into(), looped: false, root: true };
        m.mount(&["-o", "nosuid,nodev,noexec"])?;
        Ok(m)
    }
    /// A partition of a drive, only to look. Not even the journal is worked off.
    pub fn look(node: &str, fs: &str) -> Result<Self> {
        let extra = match fs {
            "ext3" | "ext4" => ",noload",
            "xfs" => ",norecovery",
            _ => "",
        };
        let m = Self { dir: Self::folder()?, node: node.into(), looped: false, root: true };
        if let Err(e) = m.mount(&["-o", &format!("ro,nosuid,nodev,noexec{extra}")]) {
            // Nothing is mounted, so only the folder goes.
            let _ = fs::remove_dir(&m.dir);
            std::mem::forget(m);
            return Err(e);
        }
        Ok(m)
    }
    /// A place in a file: a disc image, or a partition of a drive's image.
    pub fn file(path: &str, place: Option<(u64, u64)>) -> Result<Self> {
        if root() {
            let m = Self { dir: Self::folder()?, node: path.into(), looped: false, root: true };
            ensure!(place.is_none(), "images of drives are changed without these rights");
            m.mount(&["-o", "ro,loop,nosuid,nodev,noexec"])?;
            return Ok(m);
        }
        let mut args = vec!["loop-setup".to_string(), "-f".into(), path.into()];
        match place {
            Some((at, size)) => args.extend(["-o".into(), at.to_string(), "-s".into(), size.to_string()]),
            None => args.push("-r".into()),
        }
        let said = service(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
        let node = said.rsplit(" as ").next().unwrap_or("").trim_end_matches('.').to_string();
        ensure!(node.starts_with("/dev/loop"), "unexpected answer: {said}");
        let mut m = Self { dir: PathBuf::new(), node, looped: true, root: false };
        let _ = exec("udevadm", &["settle"], None, SHORT);
        // The desktop may have been quicker.
        if let Err(e) = service(&["mount", "-b", &m.node]) {
            ensure!(e.to_string().contains("already mounted"), "{e}");
        }
        let dir = exec("findmnt", &["-nro", "TARGET", &m.node], None, SHORT)?.stdout;
        m.dir = dir.lines().next().context("it was not mounted")?.replace("\\x20", " ").into();
        Ok(m)
    }
    fn folder() -> Result<PathBuf> {
        let id = read("/proc/sys/kernel/random/uuid").context("no random name")?;
        let dir = PathBuf::from(format!("/run/system-monitor-{id}"));
        fs::create_dir(&dir)?;
        Ok(dir)
    }
    fn mount(&self, options: &[&str]) -> Result<()> {
        let dir = self.dir.to_string_lossy();
        let mut args = options.to_vec();
        args.extend([self.node.as_str(), &dir]);
        let done = exec("mount", &args, None, SHORT)?;
        ensure!(done.success, "cannot mount {}: {}", self.node, done.stderr.trim());
        Ok(())
    }
    /// Write everything out and let go. Errors of writing show only now.
    pub fn close(mut self) -> Result<()> {
        self.release()
    }
    fn release(&mut self) -> Result<()> {
        if self.node.is_empty() {
            return Ok(());
        }
        let node = std::mem::take(&mut self.node);
        if self.root {
            let dir = self.dir.to_string_lossy().into_owned();
            let done = exec("umount", &[&dir], None, Duration::from_secs(3600))?;
            ensure!(done.success, "cannot unmount: {}", done.stderr.trim());
            fs::remove_dir(&self.dir)?;
            return Ok(());
        }
        let ended =
            if self.dir.as_os_str().is_empty() { Ok(String::new()) } else { service(&["unmount", "-b", &node]) };
        // It mostly goes away by itself with the last one that used it.
        let there = Path::new("/sys/block").join(node.trim_start_matches("/dev/")).join("loop/backing_file");
        if self.looped && there.exists() {
            let _ = service(&["loop-delete", "-b", &node]);
        }
        ended.map(|_| ())
    }
}
impl Drop for Mounted {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

// ---------------------------------------------------------------- the files of a disc

pub struct Files {
    /// Path below the disc, and size; folders have none.
    pub all: Vec<(PathBuf, Option<u64>)>,
    pub windows: bool,
    /// Some file is too large for FAT32.
    pub large: bool,
}

/// All that lies on a disc, folders before what is in them.
pub fn files(disc: &Path) -> Result<Files> {
    let (mut all, mut open) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(dir) = open.pop() {
        let mut inside: Vec<_> = fs::read_dir(disc.join(&dir))?.collect::<std::io::Result<_>>()?;
        inside.sort_by_key(|e| e.file_name());
        for e in inside {
            let (path, about) = (dir.join(e.file_name()), e.metadata()?);
            if about.is_dir() {
                open.push(path.clone());
                all.push((path, None));
            } else if about.is_file() {
                all.push((path, Some(about.len())));
            }
            // FAT has no links; discs for UEFI do without them.
        }
        ensure!(all.len() < 500_000, "there are too many files on this disc");
    }
    let has = |p: &str| all.iter().any(|(f, s)| s.is_some() && f.to_string_lossy().eq_ignore_ascii_case(p));
    ensure!(
        ["efi/boot/bootx64.efi", "efi/boot/bootaa64.efi", "efi/boot/bootia32.efi"].iter().any(|p| has(p)),
        "UEFI cannot start from the files of this disc. Write it byte by byte instead"
    );
    let windows = has("sources/boot.wim");
    let large = all.iter().any(|(_, s)| s.is_some_and(|s| s >= FAT_MOST));
    ensure!(
        !large || windows,
        "a file on it is too large for a stick that UEFI can read. Write it byte by byte instead"
    );
    Ok(Files { all, windows, large })
}

impl Files {
    /// What the first of two partitions of a Windows stick holds: all it takes to start the setup.
    /// Setup searches the other partitions for the rest.
    pub fn start(&self) -> Vec<(PathBuf, Option<u64>)> {
        let own = |p: &Path| {
            let p = p.to_string_lossy().to_lowercase();
            !p.starts_with("sources/") || p == "sources/boot.wim"
        };
        self.all.iter().filter(|(p, _)| own(p)).cloned().collect()
    }
}

/// Room that files take on a file system, with some to spare.
pub fn room(files: &[(PathBuf, Option<u64>)]) -> u64 {
    let used: u64 = files.iter().map(|(_, s)| s.unwrap_or(0).next_multiple_of(64 << 10) + (64 << 10)).sum();
    (used + used / 50 + (64 << 20)).next_multiple_of(1 << 20)
}

pub fn answers(dir: &Path, windows: &Windows) -> Result<()> {
    if windows.asks() {
        fs::write(dir.join("autounattend.xml"), windows.answers())?;
    }
    Ok(())
}

/// Whether two files are the same. `tell` gets the bytes that were read.
pub fn equal(a: &Path, b: &Path, tell: &mut dyn FnMut(u64)) -> Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(b.read(&mut y)? == 0);
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return Ok(false);
        }
        tell(n as u64);
    }
}

/// A pattern that is different at each place, to find sticks that claim more room than they have.
pub fn pattern(buffer: &mut [u8], at: u64) {
    for (i, word) in buffer.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let n = at + i as u64 * 8;
        *word = (n ^ (n << 23).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5bd1_e995).to_le_bytes();
    }
}

/// Read one stretch from the drive itself.
pub fn stretch(f: &mut File, at: u64, buffer: &mut [u8]) -> Result<()> {
    f.seek(SeekFrom::Start(at))?;
    f.read_exact(buffer).with_context(|| format!("cannot read at {at}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_for_the_setup() {
        let all = Windows { any_pc: true, local_account: true, no_tracking: true }.answers();
        for part in ["windowsPE", "BypassTPMCheck", "BypassNRO", "ProtectYourPC", "specialize", "oobeSystem"] {
            assert!(all.contains(part), "{part}");
        }
        assert_eq!(all.matches("<settings").count(), all.matches("</settings>").count());
        assert!(!Windows::default().asks());
        assert!(!Windows { any_pc: true, ..Windows::default() }.answers().contains("BypassNRO"));
    }

    #[test]
    fn the_first_partition_holds_what_starts() {
        let f = |p: &str, s: u64| (PathBuf::from(p), Some(s));
        let all =
            vec![f("bootmgr.efi", 1), f("sources/boot.wim", 5), f("sources/install.wim", 9), f("sources/lang.ini", 1)];
        let start = Files { all, windows: true, large: true }.start();
        assert_eq!(
            start.iter().map(|(p, _)| p.to_str().unwrap()).collect::<Vec<_>>(),
            ["bootmgr.efi", "sources/boot.wim"]
        );
    }

    #[test]
    fn no_drive_inside_the_pc_is_a_stick() {
        for d in fs::read_dir("/sys/block").into_iter().flatten().flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            let inside = !fs::canonicalize(d.path()).unwrap().to_string_lossy().contains("/usb");
            assert!(!(inside && !name.starts_with("mmcblk") && is_stick(&name)), "{name}");
        }
    }
}
