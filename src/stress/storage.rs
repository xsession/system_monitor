//! Drive test: write a temporary file, read it back and compare every byte,
//! past the system's file cache. The file is removed afterwards.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use super::cpu::mix;
use super::{Config, Control, Worker};
use crate::util::now_ms;

const SECTOR: usize = 4096;
const BLOCK: usize = 1 << 20;
const SECTORS: u64 = (BLOCK / SECTOR) as u64;

/// Unbuffered transfers need memory aligned to the drive's sectors.
#[derive(Clone, Copy)]
#[repr(C, align(4096))]
pub(crate) struct Sector([u64; SECTOR / 8]);

pub(crate) struct Buffer(Vec<Sector>);

impl Buffer {
    pub(crate) fn new(bytes: usize) -> Self {
        Self(vec![Sector([0; SECTOR / 8]); bytes / SECTOR])
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: Sector is plain integers without padding.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), self.0.len() * SECTOR) }
    }

    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and every bit pattern is a valid Sector.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), self.0.len() * SECTOR) }
    }
}

/// Contents of a sector: depends on its position, so a misplaced one is found
/// too, and on how often it was written, so a lost write is found.
fn word(seed: u64, i: usize) -> u64 {
    seed.wrapping_add((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

fn seed(sector: u64, generation: u8) -> u64 {
    mix(sector << 8 | u64::from(generation))
}

struct Disk {
    file: File,
    path: PathBuf,
    generations: Vec<AtomicU8>,
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Disk {
    fn create(folder: &Path, bytes: u64) -> Result<Self> {
        let path = folder.join(format!("system-monitor-test-{}-{}.tmp", std::process::id(), now_ms()));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_DIRECT);
        #[cfg(windows)]
        {
            const NO_BUFFERING: u32 = 0x2000_0000;
            const WRITE_THROUGH: u32 = 0x8000_0000;
            std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, NO_BUFFERING | WRITE_THROUGH);
        }
        let file = options.open(&path).with_context(|| {
            format!("could not create an unbuffered test file in {}; choose a folder on a real drive", folder.display())
        })?;
        #[cfg(target_vendor = "apple")]
        // SAFETY: a plain fcntl call on a descriptor we own.
        unsafe {
            libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&file), libc::F_NOCACHE, 1);
        }
        let generations = (0..bytes / SECTOR as u64).map(|_| AtomicU8::new(0)).collect();
        Ok(Self { file, path, generations })
    }

    fn sectors(&self) -> u64 {
        self.generations.len() as u64
    }

    /// Prepare the next contents of the sectors from `sector` on.
    fn fill(&self, buffer: &mut Buffer, sector: u64) {
        for (n, s) in buffer.0.iter_mut().enumerate() {
            let at = sector + n as u64;
            let seed = seed(at, self.generations[at as usize].fetch_add(1, Relaxed).wrapping_add(1));
            s.0.iter_mut().enumerate().for_each(|(i, v)| *v = word(seed, i));
        }
    }

    fn write(&self, buffer: &Buffer, sector: u64) -> std::io::Result<()> {
        let (bytes, offset) = (buffer.bytes(), sector * SECTOR as u64);
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::write_all_at(&self.file, bytes, offset);
        #[cfg(windows)]
        {
            let n = std::os::windows::fs::FileExt::seek_write(&self.file, bytes, offset)?;
            if n == bytes.len() { Ok(()) } else { Err(std::io::ErrorKind::WriteZero.into()) }
        }
    }

    fn read(&self, buffer: &mut Buffer, sector: u64) -> std::io::Result<()> {
        let (bytes, offset) = (buffer.bytes_mut(), sector * SECTOR as u64);
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_exact_at(&self.file, bytes, offset);
        #[cfg(windows)]
        {
            let n = std::os::windows::fs::FileExt::seek_read(&self.file, bytes, offset)?;
            if n == bytes.len() { Ok(()) } else { Err(std::io::ErrorKind::UnexpectedEof.into()) }
        }
    }

    /// Sectors whose contents are not what was last written.
    fn wrong(&self, buffer: &Buffer, sector: u64) -> u64 {
        let good = |(n, s): (usize, &Sector)| {
            let at = sector + n as u64;
            let seed = seed(at, self.generations[at as usize].load(Relaxed));
            s.0.iter().enumerate().all(|(i, v)| *v == word(seed, i))
        };
        buffer.0.iter().enumerate().filter(|x| !good(*x)).count() as u64
    }
}

/// Totals of one kind of access.
struct Tally<'a> {
    worker: &'a Worker,
    /// Megabytes or operations.
    done: f64,
    seconds: f64,
}

impl Tally<'_> {
    fn add(&mut self, done: f64, seconds: f64) {
        self.done += done;
        self.seconds += seconds;
        if self.seconds > 0.0 {
            self.worker.measured(self.done / self.seconds);
        }
    }
}

/// Folders worth testing: one per mounted drive the user can write to.
#[derive(Debug, Serialize)]
pub struct Target {
    pub folder: PathBuf,
    pub name: String,
    pub free: u64,
}

pub fn targets(own: &Path) -> Vec<Target> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut out: Vec<Target> = Vec::new();
    let Ok(disks) = disks else { return out };
    let mut add = |folder: PathBuf| {
        let Some((name, free)) = free_space(&disks, &folder) else { return };
        if out.iter().all(|t| t.name != name) {
            out.push(Target { folder, name, free });
        }
    };
    add(own.to_path_buf());
    for d in disks.iter() {
        let writable = std::fs::metadata(d.mount_point()).is_ok_and(|m| !m.permissions().readonly());
        #[cfg(unix)]
        // SAFETY: access() only reads the path, which ends in a zero byte.
        let writable = writable
            && std::ffi::CString::new(d.mount_point().as_os_str().as_encoded_bytes())
                .is_ok_and(|p| unsafe { libc::access(p.as_ptr(), libc::W_OK) } == 0);
        if writable && d.total_space() > 1 << 30 {
            add(d.mount_point().to_path_buf());
        }
    }
    out
}

/// The drive a folder is on, and the room left there.
fn free_space(disks: &sysinfo::Disks, folder: &Path) -> Option<(String, u64)> {
    let folder = folder.ancestors().find_map(|a| std::fs::canonicalize(a).ok())?;
    let on = |d: &&sysinfo::Disk| std::fs::canonicalize(d.mount_point()).is_ok_and(|m| folder.starts_with(m));
    let disk = disks.iter().filter(on).max_by_key(|d| d.mount_point().as_os_str().len())?;
    Some((disk.name().to_string_lossy().into_owned(), disk.available_space()))
}

pub fn run(config: &Config, control: &Control) -> Result<()> {
    let folder = config.folder.clone().unwrap_or_else(std::env::temp_dir);
    let bytes = config.memory_mb.unwrap_or(1024) << 20;
    let room = sysinfo::Disks::new_with_refreshed_list().ok().and_then(|d| free_space(&d, &folder)).map(|(_, f)| f);
    ensure!(
        room.is_none_or(|r| r > bytes + (1 << 30)),
        "the drive with {} is too full: the test file needs {} MiB and leaves 1 GiB free",
        folder.display(),
        bytes >> 20
    );
    let disk = Disk::create(&folder, bytes)?;
    let queue = config.threads.unwrap_or(8).min(256);
    let place = folder.display();
    let writer = control.worker(format!("{place}: writing, 1 MiB blocks"), "MB/s write");
    let reader = control.worker(format!("{place}: reading, 1 MiB blocks"), "MB/s read");
    let random_reader = control.worker(format!("{place}: random reads, 4 KiB, {queue} at once"), "IOPS read");
    let random_writer = control.worker(format!("{place}: random writes, 4 KiB, {queue} at once"), "IOPS write");
    let tally = |worker| Tally { worker, done: 0.0, seconds: 0.0 };
    let (mut writes, mut reads) = (tally(&writer), tally(&reader));
    let (mut random_reads, mut random_writes) = (tally(&random_reader), tally(&random_writer));
    let phase = Duration::from_secs_f64((config.seconds as f64 / 5.0).clamp(0.5, 15.0));

    let mut buffer = Buffer::new(BLOCK);
    let check = |buffer: &mut Buffer, sector, worker: &Worker| -> f64 {
        let started = Instant::now();
        let result = disk.read(buffer, sector);
        let took = started.elapsed().as_secs_f64();
        match result {
            Ok(()) => {
                let wrong = disk.wrong(buffer, sector);
                if wrong > 0 {
                    worker.error(wrong, || format!("wrong data near byte {:#x}", sector * SECTOR as u64));
                }
            }
            Err(e) => worker.error(1, || format!("reading failed at byte {:#x}: {e}", sector * SECTOR as u64)),
        }
        took
    };
    // On a slow drive only the part that could be written in time is used.
    let mut blocks = disk.sectors() / SECTORS;
    let mut round = 0;
    while !control.stopped() {
        // The file is written once per round, so that long tests wear an SSD no
        // more than they must.
        let started = Instant::now();
        for block in 0..blocks {
            if control.stopped() {
                return Ok(());
            }
            if round == 0 && block >= 16 && started.elapsed() > phase * 2 {
                blocks = block;
                break;
            }
            disk.fill(&mut buffer, block * SECTORS);
            let started = Instant::now();
            let result = disk.write(&buffer, block * SECTORS);
            if let Err(e) = result {
                ensure!(e.kind() != std::io::ErrorKind::StorageFull, "the drive is full");
                writer.error(1, || format!("writing failed at block {block}: {e}"));
            }
            writes.add(BLOCK as f64 / 1e6, started.elapsed().as_secs_f64());
        }
        let started = Instant::now();
        for block in 0..blocks {
            // Once around in any case would take too long on a hard disk.
            if control.stopped() || started.elapsed() > phase {
                break;
            }
            let took = check(&mut buffer, block * SECTORS, &reader);
            reads.add(BLOCK as f64 / 1e6, took);
        }
        for write in [false, true] {
            let count = AtomicU64::new(0);
            let started = Instant::now();
            std::thread::scope(|s| {
                for lane in 0..queue as u64 {
                    let (disk, count, random_reader, random_writer) = (&disk, &count, &random_reader, &random_writer);
                    s.spawn(move || {
                        let mut small = Buffer::new(SECTOR);
                        // Lanes never share a sector, so contents stay predictable.
                        let lanes = blocks * SECTORS / queue as u64;
                        let mut random = mix(lane ^ round << 32 ^ 0xD15C);
                        while !control.stopped() && started.elapsed() < phase {
                            random = mix(random);
                            let sector = random % lanes * queue as u64 + lane;
                            let place = sector * SECTOR as u64;
                            if write {
                                disk.fill(&mut small, sector);
                                if let Err(e) = disk.write(&small, sector) {
                                    random_writer.error(1, || format!("writing failed at byte {place:#x}: {e}"));
                                }
                            } else {
                                match disk.read(&mut small, sector) {
                                    Ok(()) if disk.wrong(&small, sector) == 0 => {}
                                    Ok(()) => random_reader.error(1, || format!("wrong data at byte {place:#x}")),
                                    Err(e) => random_reader.error(1, || format!("reading failed at {place:#x}: {e}")),
                                }
                            }
                            count.fetch_add(1, Relaxed);
                        }
                    });
                }
            });
            let tally = if write { &mut random_writes } else { &mut random_reads };
            tally.add(count.load(Relaxed) as f64, started.elapsed().as_secs_f64());
        }
        round += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_lost_and_damaged_sectors() {
        // Next to the build output: /tmp may be memory, which has no unbuffered access.
        let folder = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let disk = Disk::create(&folder, 4 * BLOCK as u64).unwrap();
        let mut buffer = Buffer::new(BLOCK);
        for block in 0..4 {
            disk.fill(&mut buffer, block * SECTORS);
            disk.write(&buffer, block * SECTORS).unwrap();
        }
        disk.read(&mut buffer, SECTORS).unwrap();
        assert_eq!(disk.wrong(&buffer, SECTORS), 0);
        assert_eq!(disk.wrong(&buffer, 0), SECTORS, "data from elsewhere");
        buffer.0[3].0[9] ^= 1;
        assert_eq!(disk.wrong(&buffer, SECTORS), 1);
        disk.generations[SECTORS as usize].fetch_add(1, Relaxed);
        buffer.0[3].0[9] ^= 1;
        assert_eq!(disk.wrong(&buffer, SECTORS), 1, "a write that never arrived");
        let path = disk.path.clone();
        drop(disk);
        assert!(!path.exists());
    }

    #[test]
    fn knows_the_drive_of_a_folder() {
        let list = targets(&std::env::current_dir().unwrap());
        assert!(list.iter().all(|t| t.free > 0), "{list:?}");
        assert!(!list.is_empty());
    }
}
