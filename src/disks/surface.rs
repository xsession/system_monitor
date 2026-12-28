//! Search for bad sectors: read a whole drive, or samples all over it, and note
//! what cannot be read. Nothing is ever written.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::hub::lock;
use crate::stress::storage::Buffer;
use crate::util::now_ms;

const BLOCK: u64 = 1 << 20;
/// The smallest piece that is told apart. Most drives use sectors of this size inside.
const PIECE: u64 = 4096;
/// Fields of the map, and blocks read by a quick check.
const CELLS: u64 = 960;
const SAMPLES: u64 = 8192;
/// A healthy drive reads a block in a few milliseconds, a hard disk in 20 or so.
const SLOW: Duration = Duration::from_millis(500);
/// Bad ranges are listed up to this many, and counted beyond.
const RANGES: usize = 1000;
/// A dying drive can take many seconds per failed read, so do not dwell on one block.
const PATIENCE: Duration = Duration::from_secs(60);
/// After this many bad blocks in a row, the drive has most likely gone.
const HOPELESS: u32 = 64;

#[derive(Debug, Clone, Serialize)]
pub struct Drive {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub parts: Vec<Part>,
}

/// A partition, and the folder it is mounted at.
#[derive(Debug, Clone, Serialize)]
pub struct Part {
    pub name: String,
    pub start: u64,
    pub size: u64,
    pub mount: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Running,
    Finished,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub drive: String,
    pub name: String,
    pub size: u64,
    pub quick: bool,
    pub state: State,
    pub error: Option<String>,
    pub started: u64,
    pub seconds: f64,
    /// Bytes read so far, and to read altogether.
    pub done: u64,
    pub total: u64,
    /// Unreadable ranges as (first byte, length).
    pub bad: Vec<(u64, u64)>,
    pub bad_bytes: u64,
    /// Blocks of 1 MiB that took unusually long, and the longest time.
    pub slow: u64,
    pub slowest_ms: u64,
    /// One letter per field of the drive: "." unread, "g"ood, "s"low, "b"ad.
    pub map: String,
    /// Reading speed per field in bytes a second. 0 where nothing was read.
    pub speeds: Vec<f32>,
}

/// Something that can be read at any place.
trait Source {
    fn read_at(&self, buffer: &mut [u8], at: u64) -> std::io::Result<usize>;
}

impl Source for File {
    fn read_at(&self, buffer: &mut [u8], at: u64) -> std::io::Result<usize> {
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_at(self, buffer, at);
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_read(self, buffer, at);
    }
}

/// Open a drive for reading, past the system's cache.
fn open(path: &str) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_DIRECT);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x2000_0000);
    let file = options.open(path);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let file = match file {
        // Some file systems cannot read past the cache.
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => File::open(path),
        f => f,
    };
    let file = file?;
    #[cfg(target_vendor = "apple")]
    // SAFETY: a plain fcntl call on a descriptor we own.
    unsafe {
        libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&file), libc::F_NOCACHE, 1);
    }
    Ok(file)
}

/// Whether an error means that there is no drive to read any more, rather than
/// a place that cannot be read.
fn gone(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    let codes = [libc::ENODEV, libc::ENXIO, libc::EBADF, libc::EINVAL, libc::ENOMEM];
    // Invalid handle, not ready, invalid parameter, no media, not connected.
    #[cfg(windows)]
    let codes = [6, 21, 87, 1112, 1167];
    e.kind() == ErrorKind::NotFound || e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

struct Reader<'a> {
    source: &'a dyn Source,
    buffer: Buffer,
    bad: Vec<(u64, u64)>,
}

impl Reader<'_> {
    fn read(&mut self, at: u64, length: u64) -> std::io::Result<()> {
        // Reads past the cache come in whole pieces. The end of the drive cuts the last one short.
        let unit = if cfg!(target_os = "linux") { PIECE } else { 512 };
        let whole = length.next_multiple_of(unit) as usize;
        let mut done = 0;
        while done < length as usize {
            match self.source.read_at(&mut self.buffer.bytes_mut()[done..whole], at + done as u64) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => done += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Read a range, and close in on what is unreadable in it.
    fn examine(&mut self, at: u64, length: u64, since: Instant) -> std::io::Result<()> {
        match self.read(at, length) {
            Ok(()) => Ok(()),
            Err(e) if gone(&e) => Err(e),
            Err(_) if length <= PIECE || since.elapsed() > PATIENCE => {
                self.bad.push((at, length));
                Ok(())
            }
            Err(_) => {
                let half = (length / 2).next_multiple_of(PIECE).min(length - 1);
                self.examine(at, half, since)?;
                self.examine(at + half, length - half, since)
            }
        }
    }
}

/// Read what `check` asks for. `tell` gets the state twice a second.
fn read_through(source: &dyn Source, check: &mut Check, stop: &AtomicBool, tell: &mut dyn FnMut(&Check)) -> Result<()> {
    let size = check.size;
    ensure!(size > 0, "the drive is empty or has no medium");
    let blocks = size.div_ceil(BLOCK);
    let step = if check.quick { (blocks / SAMPLES).max(1) } else { 1 };
    let cells = blocks.div_ceil(step).min(CELLS);
    check.total = (0..blocks).step_by(step as usize).map(|b| BLOCK.min(size - b * BLOCK)).sum();
    let mut map = vec![b'.'; cells as usize];
    let mut pace = vec![(0u64, 0f64); cells as usize];
    let mut reader = Reader { source, buffer: Buffer::new(BLOCK as usize), bad: Vec::new() };
    let begin = Instant::now();
    let mut told = Instant::now();
    let mut in_a_row = 0;
    let mut result = Ok(());
    for block in (0..blocks).step_by(step as usize) {
        if stop.load(Relaxed) {
            check.state = State::Stopped;
            break;
        }
        let (at, length) = (block * BLOCK, BLOCK.min(size - block * BLOCK));
        let cell = (u128::from(block) * u128::from(cells) / u128::from(blocks)) as usize;
        let started = Instant::now();
        if let Err(e) = reader.examine(at, length, started) {
            result = Err(e).with_context(|| format!("the drive stopped answering at byte {at}"));
            break;
        }
        let took = started.elapsed();
        check.done += length;
        let bad: u64 = reader.bad.iter().map(|b| b.1).sum();
        in_a_row = if bad > 0 { in_a_row + 1 } else { 0 };
        if bad > 0 {
            map[cell] = b'b';
            check.bad_bytes += bad;
            for (at, length) in reader.bad.drain(..) {
                let known = check.bad.len();
                match check.bad.last_mut() {
                    Some(last) if last.0 + last.1 == at => last.1 += length,
                    _ if known < RANGES => check.bad.push((at, length)),
                    _ => {}
                }
            }
            if in_a_row >= HOPELESS {
                result = Err(anyhow::anyhow!(
                    "{HOPELESS} MiB in a row cannot be read. The drive may have failed or come loose"
                ));
                break;
            }
        } else {
            pace[cell].0 += length;
            pace[cell].1 += took.as_secs_f64();
            // The first read may have to wake the drive.
            if took > SLOW && block > 0 {
                check.slow += 1;
                if map[cell] != b'b' {
                    map[cell] = b's';
                }
            } else if map[cell] == b'.' {
                map[cell] = b'g';
            }
            if block > 0 {
                check.slowest_ms = check.slowest_ms.max(took.as_millis() as u64);
            }
        }
        if told.elapsed() > Duration::from_millis(500) {
            told = Instant::now();
            sum_up(check, &map, &pace, begin);
            tell(check);
        }
    }
    sum_up(check, &map, &pace, begin);
    if check.state == State::Running && result.is_ok() {
        check.state = State::Finished;
    }
    result
}

fn sum_up(check: &mut Check, map: &[u8], pace: &[(u64, f64)], begin: Instant) {
    check.seconds = begin.elapsed().as_secs_f64();
    check.map = map.iter().map(|b| char::from(*b)).collect();
    check.speeds = pace.iter().map(|(b, s)| if *s > 0.0 { (*b as f64 / s) as f32 } else { 0.0 }).collect();
}

/// Check a drive, or any other file, in this process.
pub fn check(drive: &Drive, quick: bool, stop: &AtomicBool, tell: &mut dyn FnMut(&Check)) -> Check {
    let mut check = fresh(drive, quick);
    let result = match open(&drive.path) {
        Ok(file) => read_through(&file, &mut check, stop, tell),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(e).context(needs_rights()),
        Err(e) => Err(e).with_context(|| format!("could not open {}", drive.path)),
    };
    if let Err(e) = result {
        check.state = State::Failed;
        check.error = Some(format!("{e:#}"));
    }
    tell(&check);
    check
}

fn fresh(drive: &Drive, quick: bool) -> Check {
    Check {
        drive: drive.path.clone(),
        name: drive.name.clone(),
        size: drive.size,
        quick,
        started: now_ms(),
        ..Check::default()
    }
}

fn needs_rights() -> &'static str {
    if cfg!(windows) {
        "reading a whole drive needs administrator rights: start System Monitor as administrator"
    } else {
        "reading a whole drive needs administrator rights: use sudo"
    }
}

/// The drive with this path. Any other file will do as well, which is handy for images.
pub fn find(path: &str) -> Result<Drive> {
    if let Some(d) = drives().into_iter().find(|d| d.path == path) {
        return Ok(d);
    }
    let meta = std::fs::metadata(path).with_context(|| format!("there is no drive {path}"))?;
    ensure!(meta.is_file(), "there is no drive {path}");
    Ok(Drive { path: path.into(), name: path.into(), size: meta.len(), parts: Vec::new() })
}

// ---------------------------------------------------------------- from the dashboard

/// Runs one check at a time and remembers the last one of each drive.
#[derive(Default)]
pub struct Checker {
    data: PathBuf,
    now: Mutex<Option<Check>>,
    stop: Mutex<Arc<AtomicBool>>,
}

impl Checker {
    pub fn new(data: &Path) -> Self {
        Self { data: data.into(), ..Self::default() }
    }

    /// The running check, or the last one since the start.
    pub fn now(&self) -> Option<Check> {
        lock(&self.now).clone()
    }

    pub fn stop(&self) {
        lock(&self.stop).store(true, Relaxed);
    }

    /// The last check of each drive.
    pub fn past(&self) -> Vec<Check> {
        let text = std::fs::read_to_string(self.data.join("surface.json")).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// `ask` allows a password window on this PC's screen if rights are missing.
    pub fn start(self: &Arc<Self>, path: &str, quick: bool, ask: bool) -> Result<()> {
        // Only real drives. Images are for the command line.
        let drive = drives().into_iter().find(|d| d.path == path).context("there is no such drive")?;
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut now = lock(&self.now);
            ensure!(now.as_ref().is_none_or(|c| c.state != State::Running), "a drive is being checked already");
            *now = Some(fresh(&drive, quick));
            *lock(&self.stop) = stop.clone();
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let mut tell = |c: &Check| *lock(&me.now) = Some(Check { state: State::Running, ..c.clone() });
            let refused = matches!(open(&drive.path), Err(e) if e.kind() == ErrorKind::PermissionDenied);
            let done = if refused && ask && cfg!(target_os = "linux") {
                with_rights(&drive, quick, &stop, &mut tell).unwrap_or_else(|e| Check {
                    state: State::Failed,
                    error: Some(format!("{e:#}")),
                    ..fresh(&drive, quick)
                })
            } else {
                check(&drive, quick, &stop, &mut tell)
            };
            if let Err(e) = me.remember(&done) {
                eprintln!("Could not save the check of the drive: {e:#}");
            }
            *lock(&me.now) = Some(done);
        });
        Ok(())
    }

    fn remember(&self, check: &Check) -> Result<()> {
        // Half a check says something only if it found something.
        if check.state != State::Finished && check.bad_bytes == 0 {
            return Ok(());
        }
        let mut all = self.past();
        all.retain(|c| (&c.name, c.size) != (&check.name, check.size));
        all.push(check.clone());
        std::fs::create_dir_all(&self.data)?;
        std::fs::write(self.data.join("surface.json"), serde_json::to_vec(&all)?)
            .context("could not write surface.json")
    }
}

/// Kills the helper if this side gives up on it.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Have the system ask for the password, and read the drive in a helper that
/// has the rights. It ends when its input closes, so it never outlives us.
fn with_rights(drive: &Drive, quick: bool, stop: &AtomicBool, tell: &mut dyn FnMut(&Check)) -> Result<Check> {
    let program = std::env::current_exe()?;
    let hint = || {
        let quick = if quick { " --quick" } else { "" };
        format!("To check it from a terminal: sudo {} surface {}{quick}", program.display(), drive.path)
    };
    let mut command = Command::new("pkexec");
    command.arg(&program).args(["surface", "--feed", &drive.path]);
    if quick {
        command.arg("--quick");
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = command.spawn().with_context(|| format!("the system cannot ask for the password. {}", hint()))?;
    let mut child = Helper(child);
    let mut input: Option<ChildStdin> = child.0.stdin.take();
    let lines = BufReader::new(child.0.stdout.take().context("no output")?).lines();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || lines.map_while(Result::ok).try_for_each(|l| send.send(l)));
    let mut last: Option<Check> = None;
    loop {
        if stop.load(Relaxed) {
            input = None;
            // It has not begun yet, so there is only the password window to close.
            if last.is_none() {
                return Ok(Check { state: State::Stopped, ..fresh(drive, quick) });
            }
        }
        match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                let c: Check = serde_json::from_str(&line).context("the helper gave an unexpected answer")?;
                tell(&c);
                last = Some(c);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(input);
    let status = child.0.wait()?;
    match last {
        Some(c) if c.state != State::Running => Ok(c),
        Some(_) => bail!("the check ended early ({status})"),
        // As its manual says: 126 for a closed window, 127 for no rights.
        None if status.code() == Some(126) => bail!("no password was given, so the drive was not read"),
        None => {
            let mut said = String::new();
            let _ = std::io::Read::read_to_string(&mut child.0.stderr.take().context("no errors")?, &mut said);
            bail!("the system did not give the rights to read the drive ({}). {}", said.trim(), hint())
        }
    }
}

// ---------------------------------------------------------------- drives

#[cfg(target_os = "linux")]
pub fn drives() -> Vec<Drive> {
    use crate::util::{read, read_num};
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mounted = |name: &str| {
        let on = |l: &str| {
            let mut words = l.split(' ');
            let source = words.next()?;
            let real = std::fs::canonicalize(source).ok()?;
            (real == Path::new("/dev").join(name)).then(|| words.next().map(unescape))?
        };
        mounts.lines().filter(|l| l.starts_with("/dev/")).find_map(on)
    };
    let bytes = |p: &Path| read_num(p).unwrap_or(0.0) as u64 * 512;
    let mut out = Vec::new();
    for dir in std::fs::read_dir("/sys/block").into_iter().flatten().flatten().map(|e| e.path()) {
        let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // These are files, memory or parts of other drives.
        let made_up = ["loop", "ram", "zram", "dm-", "md", "nbd"].iter().any(|p| name.starts_with(p));
        let size = bytes(&dir.join("size"));
        // An empty optical drive claims 1 GiB.
        if made_up || size == 0 || (name.starts_with("sr") && size == 0x1f_ffff * 512) {
            continue;
        }
        let mut parts: Vec<Part> = Vec::new();
        for part in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if part.join("partition").exists() {
                let name = part.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let mount = mounted(&name);
                parts.push(Part { mount, start: bytes(&part.join("start")), size: bytes(&part.join("size")), name });
            }
        }
        parts.sort_by_key(|p| p.start);
        if parts.is_empty()
            && let Some(mount) = mounted(&name)
        {
            parts.push(Part { name: name.clone(), start: 0, size, mount: Some(mount) });
        }
        let model = read(dir.join("device/model")).unwrap_or_else(|| name.clone());
        out.push(Drive { path: format!("/dev/{name}"), name: model, size, parts });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Spaces and the like are written as "\040" in the list of mounts.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn unescape(text: &str) -> String {
    let mut out = Vec::new();
    let mut rest: VecDeque<u8> = text.bytes().collect();
    while let Some(b) = rest.pop_front() {
        let digits: Vec<u8> = rest.iter().take(3).copied().collect();
        let octal = digits.len() == 3 && digits.iter().all(|d| (b'0'..=b'7').contains(d));
        if b == b'\\' && octal {
            rest.drain(..3);
            out.push(digits.iter().fold(0u32, |n, d| n * 8 + u32::from(d - b'0')) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(windows)]
pub fn drives() -> Vec<Drive> {
    const SCRIPT: &str = "Get-Disk | ForEach-Object { \"D|$($_.Number)|$($_.Size)|$($_.FriendlyName)\" }; Get-Partition | ForEach-Object { \"P|$($_.DiskNumber)|$($_.Offset)|$($_.Size)|$($_.DriveLetter)|$($_.PartitionNumber)\" }";
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    parse_windows(&crate::util::run("powershell.exe", &args, Duration::from_secs(40)).unwrap_or_default())
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_windows(text: &str) -> Vec<Drive> {
    let mut out: Vec<Drive> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.trim().split('|').collect();
        let number = |i: usize| f.get(i).and_then(|n| n.parse::<u64>().ok());
        let path = format!(r"\\.\PhysicalDrive{}", f.get(1).unwrap_or(&""));
        match f[0] {
            "D" if f.len() >= 4 && number(1).is_some() => {
                out.push(Drive { path, name: f[3].trim().into(), size: number(2).unwrap_or(0), parts: Vec::new() });
            }
            "P" if f.len() >= 6 => {
                let Some(d) = out.iter_mut().find(|d| d.path == path) else { continue };
                // A partition without a letter has a zero byte there.
                let letter = f[4].chars().find(char::is_ascii_alphabetic);
                d.parts.push(Part {
                    name: format!("Partition {}", f[5].trim()),
                    start: number(2).unwrap_or(0),
                    size: number(3).unwrap_or(0),
                    mount: letter.map(|l| format!(r"{l}:\")),
                });
            }
            _ => {}
        }
    }
    out.retain(|d| d.size > 0);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

#[cfg(target_os = "macos")]
pub fn drives() -> Vec<Drive> {
    parse_macos(&crate::util::run("diskutil", &["info", "-all"], Duration::from_secs(20)).unwrap_or_default())
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn parse_macos(text: &str) -> Vec<Drive> {
    let one = |part: &str| {
        let get = |key: &str| {
            part.lines().find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix(':').map(str::trim))
        };
        let real = get("Whole") == Some("Yes") && get("Virtual").is_none_or(|v| v == "No");
        let size = get("Disk Size")?.split_once('(')?.1.split(' ').next()?.parse().ok()?;
        // The raw device skips the cache and is far faster.
        let path = get("Device Node")?.replacen("/dev/", "/dev/r", 1);
        real.then(|| Drive { path, name: get("Device / Media Name").unwrap_or("").into(), size, parts: Vec::new() })
    };
    text.split("**********").filter_map(one).collect()
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn drives() -> Vec<Drive> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drive with some bad sectors.
    struct Fake {
        size: u64,
        bad: Vec<u64>,
        /// Everything from here on answers "no such device".
        end: u64,
    }

    impl Source for Fake {
        fn read_at(&self, buffer: &mut [u8], at: u64) -> std::io::Result<usize> {
            let end = (at + buffer.len() as u64).min(self.size);
            if at >= self.end {
                return Err(std::io::Error::from_raw_os_error(if cfg!(windows) { 1167 } else { 6 }));
            }
            // As a real drive does, hand over what comes before the bad sector.
            match self.bad.iter().filter(|b| **b + 512 > at && **b < end).min() {
                Some(b) if *b / PIECE * PIECE > at => Ok((b / PIECE * PIECE - at) as usize),
                Some(_) => Err(std::io::Error::from_raw_os_error(if cfg!(windows) { 23 } else { 5 })),
                None => Ok((end - at) as usize),
            }
        }
    }

    fn examine(fake: &Fake, quick: bool) -> (Check, Result<()>) {
        let mut check = Check { size: fake.size, quick, ..Check::default() };
        let result = read_through(fake, &mut check, &AtomicBool::new(false), &mut |_| {});
        (check, result)
    }

    #[test]
    fn bad_sectors_are_found_and_nothing_else() {
        let size = 40 * BLOCK + 1536;
        // Two neighbours, one alone, and one in the last, odd piece.
        let bad = vec![5 * BLOCK + 512, 5 * BLOCK + 4096, 9 * BLOCK + 700 * 1024, 40 * BLOCK + 1024];
        let (c, result) = examine(&Fake { size, bad, end: u64::MAX }, false);
        result.unwrap();
        assert_eq!(c.bad, [(5 * BLOCK, 8192), (9 * BLOCK + 700 * 1024, 4096), (40 * BLOCK, 1536)]);
        assert_eq!((c.bad_bytes, c.done, c.total, c.state), (8192 + 4096 + 1536, size, size, State::Finished));
        assert_eq!(c.map.len(), 41);
        assert_eq!(c.map.matches('b').count(), 3, "{}", c.map);
        assert_eq!(c.map.matches('g').count(), 38, "{}", c.map);
        let (c, _) = examine(&Fake { size, bad: vec![], end: u64::MAX }, false);
        assert!(c.bad.is_empty() && !c.map.contains('b'));
    }

    #[test]
    fn a_drive_that_goes_away_is_no_bad_sector() {
        let (c, result) = examine(&Fake { size: 40 * BLOCK, bad: vec![], end: 7 * BLOCK }, false);
        assert!(result.unwrap_err().to_string().contains("stopped answering"));
        assert!(c.bad.is_empty() && c.done == 7 * BLOCK);
        // One that fails everywhere is given up on, rather than read for days.
        let bad = (0..200 * BLOCK / PIECE).map(|n| n * PIECE).collect();
        let (c, result) = examine(&Fake { size: 200 * BLOCK, bad, end: u64::MAX }, false);
        assert!(result.is_err() && c.done == u64::from(HOPELESS) * BLOCK && c.bad.len() == 1);
    }

    #[test]
    fn a_quick_check_looks_everywhere() {
        let size = 100_000 * BLOCK;
        let (c, _) = examine(&Fake { size, bad: vec![], end: u64::MAX }, true);
        assert!(c.total < size / 10 && c.done == c.total);
        assert_eq!(c.map, "g".repeat(CELLS as usize));
    }

    #[test]
    fn lists_of_drives_are_understood() {
        let w = parse_windows(
            "D|0|1000204886016|Samsung SSD 870\r\nP|0|1048576|999|C|2\r\nP|0|0|5|\0|1\r\nD|1|0|Reader\r\n",
        );
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].path.as_str(), w[0].name.as_str()), (r"\\.\PhysicalDrive0", "Samsung SSD 870"));
        assert_eq!((w[0].parts[0].mount.as_deref(), w[0].parts[1].mount.as_deref()), (Some(r"C:\"), None));
        let m = "**********\n   Device Node:   /dev/disk0\n   Whole:   Yes\n   Device / Media Name:   APPLE SSD\n   Disk Size:   500.3 GB (500277790720 Bytes) (exactly 977105060 512-Byte-Units)\n   Virtual:  No\n**********\n   Device Node: /dev/disk0s1\n   Whole: No\n   Disk Size: 1 GB (5 Bytes)\n";
        let m = parse_macos(m);
        assert_eq!((m.len(), m[0].path.as_str(), m[0].size), (1, "/dev/rdisk0", 500_277_790_720));
        assert_eq!(unescape(r"/media/my\040disk\1"), r"/media/my disk\1");
    }

    #[test]
    fn a_file_can_be_checked_like_a_drive() {
        let path = std::env::temp_dir().join(format!("system-monitor-surface-{}", std::process::id()));
        std::fs::write(&path, vec![7u8; 3 * BLOCK as usize + 100]).unwrap();
        let drive = find(path.to_str().unwrap()).unwrap();
        let c = check(&drive, false, &AtomicBool::new(false), &mut |_| {});
        let _ = std::fs::remove_file(&path);
        assert_eq!((c.state, c.error, c.done), (State::Finished, None, 3 * BLOCK + 100));
        assert!(find("/no/such/drive").is_err());
    }
}
