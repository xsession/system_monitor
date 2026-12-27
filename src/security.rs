//! Signs of weak spots, malware and break-ins on this PC. Every check looks for
//! one well-known trace and says what it saw. It is no virus scanner: it does
//! not search files, and malware that hides well stays unseen.
//!
//! Checks only read. They never stop a program, block a connection or probe
//! another machine.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::drivers::{Fix, Status};
use crate::model::{Category, Kind, Reading};
use crate::network::{Look, Medium, State};
use crate::util::run;

/// Checks whose findings raise an alert: sensor id and name.
const SERIOUS: [(&str, &str); 9] = [
    ("remote-shell", "Shell controlled over the network"),
    ("hidden-program", "Hidden program"),
    ("disguised", "Program posing as part of the system"),
    ("miner", "Cryptocurrency miner"),
    ("break-in", "Login after many wrong passwords"),
    ("scanning", "Program searching the network"),
    ("gateway", "Router changed its identity"),
    ("open-control", "This PC can be controlled from the network"),
    ("antivirus", "Virus protection"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// One of `SERIOUS`, or any other word for the rest.
    pub check: &'static str,
    /// The same for the same cause, so that it can be recognised.
    pub key: String,
    pub title: String,
    pub detail: String,
    pub fixes: Vec<Fix>,
}

fn found(
    check: &'static str,
    of: impl std::fmt::Display,
    title: impl Into<String>,
    detail: impl Into<String>,
    fixes: Vec<Fix>,
) -> Found {
    Found { check, key: format!("{check}:{of}"), title: title.into(), detail: detail.into(), fixes }
}

fn serious(check: &str) -> bool {
    SERIOUS.iter().any(|(id, _)| *id == check)
}

#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    pub key: String,
    pub status: Status,
    pub title: String,
    pub detail: String,
    pub fixes: Vec<Fix>,
    pub since: u64,
    /// When it was last seen, if it is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// The user said this is fine.
    pub expected: bool,
}

/// What stays on disk.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    expected: BTreeSet<String>,
    /// Programs that start by themselves, as found the first time.
    startup: Option<BTreeMap<String, String>>,
}

/// Findings so far, and what the user said about them.
pub struct Guard {
    path: PathBuf,
    saved: Saved,
    known: Vec<(Found, u64, Option<u64>)>,
    pub memory: Memory,
}

/// What the checks remember between two looks.
#[derive(Default)]
pub struct Memory {
    slow: Option<Instant>,
    hourly: Option<Instant>,
    slow_found: Vec<Found>,
    hourly_found: Vec<Found>,
    /// Router address and hardware address per network, and how often its link changed.
    #[cfg(target_os = "linux")]
    routers: HashMap<String, (String, String, String)>,
    #[cfg(target_os = "linux")]
    resets: Option<u64>,
    /// Programs that start by themselves now.
    startup: BTreeMap<String, String>,
}

impl Guard {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("security.json");
        let saved = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path, saved, known: Vec::new(), memory: Memory::default() }
    }

    fn save(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, serde_json::to_vec_pretty(&self.saved)?).context("could not save security.json")
    }

    pub fn expect(&mut self, key: &str, expected: bool) -> Result<()> {
        if expected {
            anyhow::ensure!(self.known.iter().any(|(f, ..)| f.key == key), "there is no such finding");
            self.saved.expected.insert(key.to_string());
        } else {
            self.saved.expected.remove(key);
        }
        self.save()
    }

    pub fn update(&mut self, now: u64, mut found: Vec<Found>) {
        if !self.memory.startup.is_empty() {
            match &self.saved.startup {
                Some(old) => found.extend(startup_changes(old, &self.memory.startup)),
                None => {
                    self.saved.startup = Some(self.memory.startup.clone());
                    if let Err(e) = self.save() {
                        eprintln!("Could not note the programs that start by themselves: {e:#}");
                    }
                }
            }
        }
        for (f, since, ended) in &mut self.known {
            match found.iter().position(|n| n.key == f.key) {
                Some(i) => {
                    if ended.take().is_some() {
                        *since = now;
                    }
                    *f = found.swap_remove(i);
                }
                None => _ = ended.get_or_insert(now),
            }
        }
        self.known.extend(found.into_iter().map(|f| (f, now, None)));
        // A short visit should still be there to read the next day.
        self.known.retain(|(_, _, ended)| ended.is_none_or(|t| now.saturating_sub(t) < 24 * 3_600_000));
        self.known.sort_by_key(|(f, since, ended)| (ended.is_some(), !serious(f.check), std::cmp::Reverse(*since)));
        self.known.truncate(200);
    }

    pub fn shown(&self) -> Vec<Shown> {
        let list = self.known.iter().map(|(f, since, ended)| Shown {
            key: f.key.clone(),
            status: match f.check {
                c if serious(c) => Status::Failed,
                "note" => Status::Info,
                _ => Status::Warning,
            },
            title: f.title.clone(),
            detail: f.detail.clone(),
            fixes: f.fixes.clone(),
            since: *since,
            ended: *ended,
            expected: self.saved.expected.contains(&f.key),
        });
        list.collect()
    }

    /// How many findings each check has right now, for alerts and graphs.
    pub fn readings(&self) -> Vec<Reading> {
        let open = |want: &dyn Fn(&str) -> bool| {
            let n = self
                .known
                .iter()
                .filter(|(f, _, ended)| ended.is_none() && want(f.check) && !self.saved.expected.contains(&f.key));
            n.count() as f64
        };
        let reading = |id: String, name: &str, n| Reading::new(id, "Security", name, Category::Network, Kind::Count, n);
        let mut list: Vec<Reading> = SERIOUS
            .iter()
            .map(|(id, name)| reading(format!("security/serious/{id}"), name, open(&|c| c == *id)))
            .collect();
        list.push(reading("security/attention".into(), "Needs attention", open(&|c| !serious(c) && c != "note")));
        list
    }
}

/// All checks. Quick ones run every time, the others now and then.
pub fn check(look: &Look, memory: &mut Memory) -> Vec<Found> {
    let mut list = Vec::new();
    remote_shells(look, &mut list);
    scanning(look, &mut list);
    exposed(look, &mut list);
    #[cfg(target_os = "linux")]
    linux::quick(look, memory, &mut list);
    if memory.slow.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
        memory.slow = Some(Instant::now());
        memory.startup = startup();
        #[cfg(target_os = "linux")]
        {
            memory.slow_found.clear();
            linux::slow(look, &mut memory.slow_found);
        }
    }
    if memory
        .hourly
        .is_none_or(|t| t.elapsed() > Duration::from_secs(if cfg!(target_os = "linux") { 3600 } else { 600 }))
    {
        memory.hourly = Some(Instant::now());
        memory.hourly_found = hourly();
    }
    list.extend(memory.slow_found.iter().chain(&memory.hourly_found).cloned());
    list
}

const SHELLS: [&str; 10] = ["sh", "bash", "dash", "zsh", "fish", "ksh", "ash", "csh", "tcsh", "busybox"];

fn end_it(pid: u32) -> Vec<Fix> {
    vec![
        Fix::text("If you did not start this yourself, disconnect the PC from the network first."),
        Fix::command("See what it is and who started it.", format!("ps -o pid,ppid,user,lstart,args -p {pid}")),
        Fix::text(
            "Then change your passwords from another device. Reinstalling the system is the only sure way to remove an intruder.",
        ),
    ]
}

/// A shell normally talks to a terminal. One that takes its input straight from
/// a connection is being operated from the other end.
fn remote_shells(look: &Look, list: &mut Vec<Found>) {
    let mut ends: HashMap<u32, (HashSet<u32>, String)> = HashMap::new();
    for s in look.sockets.iter().filter(|s| !s.udp && s.state == State::Open && !s.local.ip().is_loopback()) {
        let Some(remote) = s.remote else { continue };
        for (pid, fd) in s.owners.iter().filter(|(_, fd)| *fd <= 2) {
            let e =
                ends.entry(*pid).or_insert_with(|| (HashSet::new(), format!("{} port {}", remote.ip(), remote.port())));
            e.0.insert(*fd);
        }
    }
    for (pid, (fds, remote)) in ends {
        let Some(label) = look.names.get(&pid) else { continue };
        let shell = SHELLS.contains(&label.split(" in ").next().unwrap_or(label))
            || SHELLS.iter().any(|s| label.contains(&format!("({s})")));
        let script = ["(python)", "(perl)", "(ruby)", "(php)", "python", "perl", "ruby", "php"]
            .iter()
            .any(|s| label.contains(s));
        if shell && fds.contains(&0) || script && fds.contains(&0) && fds.contains(&1) {
            list.push(found(
                "remote-shell",
                format!("{pid}:{remote}"),
                "A shell is controlled over the network",
                format!("{label} (process {pid}) takes its commands from {remote}. Break-ins often use this to run commands on a PC."),
                end_it(pid),
            ));
        }
    }
}

/// One program knocking at the same door of many machines.
fn scanning(look: &Look, list: &mut Vec<Found>) {
    let mut doors: HashMap<(String, u16), HashSet<std::net::IpAddr>> = HashMap::new();
    for s in look.sockets.iter().filter(|s| s.state == State::Trying) {
        if let Some(r) = s.remote {
            doors.entry((look.program(s), r.port())).or_default().insert(r.ip());
        }
    }
    for ((program, port), hosts) in doors.into_iter().filter(|(_, h)| h.len() >= 20) {
        list.push(found(
            "scanning",
            format!("{program}:{port}"),
            format!("{program} is searching the network"),
            format!("It is trying to reach port {port} on {} addresses at once. Worms spread this way; so do network scanners you may have started yourself.", hosts.len()),
            vec![Fix::text("If you do not know the program, end it and disconnect the PC from the network.")],
        ));
    }
}

/// Services that should not be open to others, and why.
const RISKY: [(u16, &str, &str); 17] = [
    (2375, "Docker's control port", "Whoever reaches it controls this PC completely, without a password."),
    (23, "Telnet", "It sends passwords in the clear. Use SSH instead."),
    (21, "FTP", "It sends passwords in the clear."),
    (139, "Windows file sharing", "A frequent target of worms. It belongs in your home network only."),
    (445, "Windows file sharing", "A frequent target of worms. It belongs in your home network only."),
    (3389, "Remote desktop", "Attackers try passwords here all day long. Use it through a VPN only."),
    (5900, "VNC", "Many VNC servers have weak passwords and no encryption."),
    (6379, "Redis", "By default it asks for no password."),
    (27017, "MongoDB", "Often runs without a password."),
    (9200, "Elasticsearch", "Often runs without a password."),
    (11211, "Memcached", "It has no password at all."),
    (5984, "CouchDB", "Check that it asks for a password."),
    (3306, "MySQL", "A database rarely needs to be reachable from other devices."),
    (5432, "PostgreSQL", "A database rarely needs to be reachable from other devices."),
    (11434, "Ollama", "It has no password, so others can use your GPU and delete models."),
    (8888, "Jupyter", "Whoever gets in can run programs on this PC."),
    (8188, "ComfyUI", "It has no password, and its extensions can run programs."),
];

fn exposed(look: &Look, list: &mut Vec<Found>) {
    for l in look.listening.iter().filter(|l| !l.udp && !l.from.is_empty()) {
        let Some((port, name, why)) = RISKY.iter().find(|r| r.0 == l.port) else { continue };
        let only_vpn = l.from.iter().all(|n| look.interfaces.iter().any(|i| i.name == *n && i.medium == Medium::Vpn));
        // Reachable through the VPN alone is how it should be done.
        if only_vpn {
            continue;
        }
        let by = if l.program == "unknown" { String::new() } else { format!(" Program: {}.", l.program) };
        list.push(found(
            if *port == 2375 { "open-control" } else { "exposed" },
            port,
            format!("{name} is open to other devices"),
            format!("Port {port} accepts connections from {}, unless a firewall blocks it. {why}{by}", l.from.join(" and ")),
            vec![Fix::text("If only this PC needs it, set the program to listen on 127.0.0.1. For a container, publish the port as 127.0.0.1:port:port.")],
        ));
    }
}

fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}")
}

/// Everything that is set to start by itself, and the keys that open this PC.
fn startup() -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    let home = dirs::home_dir().unwrap_or_default();
    let folders: Vec<PathBuf> = if cfg!(target_os = "linux") {
        let config = dirs::config_dir().unwrap_or_default();
        vec![
            config.join("autostart"),
            config.join("systemd/user"),
            "/etc/xdg/autostart".into(),
            "/etc/systemd/system".into(),
            "/etc/cron.d".into(),
            "/etc/cron.hourly".into(),
            "/etc/cron.daily".into(),
            "/etc/profile.d".into(),
        ]
    } else if cfg!(target_os = "macos") {
        vec![home.join("Library/LaunchAgents"), "/Library/LaunchAgents".into(), "/Library/LaunchDaemons".into()]
    } else if cfg!(windows) {
        let programs = "Microsoft/Windows/Start Menu/Programs/Startup";
        let shared = std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join(programs));
        dirs::config_dir().map(|c| c.join(programs)).into_iter().chain(shared).collect()
    } else {
        Vec::new()
    };
    let mut files = vec![home.join(".ssh/authorized_keys"), "/etc/crontab".into(), "/etc/ld.so.preload".into()];
    for f in folders {
        files.extend(std::fs::read_dir(f).into_iter().flatten().flatten().map(|e| e.path()));
    }
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Links only switch things on that are listed elsewhere; snaps change with every update.
        let link = f.symlink_metadata().map_or(true, |m| !m.is_file());
        if link || name.starts_with("snap") || name.contains("system-monitor") || name.starts_with('.') {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&f) {
            all.insert(f.to_string_lossy().into_owned(), fingerprint(&bytes));
        }
    }
    if cfg!(windows) {
        for root in ["HKCU", "HKLM"] {
            let key = format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\Run");
            let text = run("reg", &["query", &key], Duration::from_secs(10)).unwrap_or_default();
            for line in text.lines().filter(|l| l.contains("REG_") && !l.contains("system-monitor")) {
                let name = line.split("REG_").next().unwrap_or("").trim();
                all.insert(format!(r"{key}\{name}"), fingerprint(line.as_bytes()));
            }
        }
    }
    // So that a PC without any is not taken for "not looked yet".
    all.insert("version".into(), "1".into());
    all
}

fn startup_changes(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Vec<Found> {
    let changed = new.iter().filter(|(path, hash)| old.get(*path) != Some(hash));
    let one = |(path, hash): (&String, &String)| {
        let word = if old.contains_key(path) { "changed" } else { "new" };
        let (title, detail) = if path.ends_with("authorized_keys") {
            (
                format!("The keys that may log in to this PC are {word}"),
                "Whoever has one of these keys can log in over SSH without a password.",
            )
        } else if path.ends_with("ld.so.preload") {
            (
                format!("A file that is loaded into every program is {word}"),
                "Few programs need this, and some malware hides itself with it.",
            )
        } else {
            (
                format!("Something that starts by itself is {word}"),
                "Installing or updating programs does this. Malware does it too, to survive a restart.",
            )
        };
        let show = if cfg!(target_os = "linux") || cfg!(target_os = "macos") {
            Fix::command("Look at it.", format!("cat '{}'", path.replace('\'', r"'\''")))
        } else {
            Fix::text("Look at it in Task Manager under Startup apps.")
        };
        let fixes = vec![show, Fix::text("If you know it, mark it as expected.")];
        found("startup", format!("{path}:{hash}"), title, format!("{path}. {detail}"), fixes)
    };
    changed.map(one).collect()
}

#[cfg(target_os = "linux")]
fn hourly() -> Vec<Found> {
    let mut list = Vec::new();
    let text = run("apt", &["list", "--upgradable"], Duration::from_secs(30)).unwrap_or_default();
    let names = security_updates(&text);
    if !names.is_empty() {
        let more = if names.len() > 6 { format!(" and {} more", names.len() - 6) } else { String::new() };
        list.push(found(
            "updates",
            "apt",
            format!("{} security update{} waiting", names.len(), if names.len() == 1 { " is" } else { "s are" }),
            format!("They close known holes in {}{more}.", names[..names.len().min(6)].join(", ")),
            vec![Fix::command("Install all updates.", "sudo apt update && sudo apt full-upgrade")],
        ));
    }
    let open: Vec<String> = std::fs::read_dir("/sys/devices/system/cpu/vulnerabilities")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| crate::util::read(f.path()).is_some_and(|t| t.starts_with("Vulnerable")))
        .map(|f| f.file_name().to_string_lossy().replace('_', " "))
        .collect();
    if !open.is_empty() {
        list.push(found(
            "processor",
            open.join(","),
            "The processor has known holes without protection",
            format!("Linux reports it as vulnerable to: {}. A malicious program or website could use them to read other programs' memory. That is difficult to do.", open.join(", ")),
            vec![Fix::text("Install the latest BIOS and the package intel-microcode or amd64-microcode."), Fix::text("Check that the kernel is not started with mitigations=off.")],
        ));
    }
    list
}

#[cfg(windows)]
fn hourly() -> Vec<Found> {
    const SCRIPT: &str = "$ErrorActionPreference='SilentlyContinue';\
$s=Get-MpComputerStatus|Select-Object AMRunningMode,RealTimeProtectionEnabled,AntivirusSignatureAge;\
$t=@(Get-MpThreat|Where-Object IsActive|ForEach-Object ThreatName);\
$f=@(Get-NetFirewallProfile|Where-Object{$_.Enabled -ne 'True'}|ForEach-Object Name);\
@{status=$s;threats=$t;firewall=$f}|ConvertTo-Json -Compress -Depth 3";
    let text = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", SCRIPT], Duration::from_secs(60));
    text.ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .map(|v| defender(&v))
        .unwrap_or_default()
}

#[cfg(any(windows, test))]
fn defender(v: &serde_json::Value) -> Vec<Found> {
    let mut list = Vec::new();
    let words = |key: &str| -> Vec<String> {
        v[key].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
    };
    let threats = words("threats");
    if !threats.is_empty() {
        let fix = vec![Fix::text("Open Windows Security > Virus & threat protection and follow its advice.")];
        list.push(found(
            "antivirus",
            format!("threat:{}", threats.join(",")),
            "Windows Defender found malware",
            format!("Still active: {}.", threats.join(", ")),
            fix,
        ));
    }
    let status = &v["status"];
    // With another virus scanner installed, Defender steps back and is "Passive" or absent.
    if status["AMRunningMode"] == "Normal" && status["RealTimeProtectionEnabled"] == false {
        let fix = vec![Fix::text(
            "Turn it on in Windows Security > Virus & threat protection. If you did not turn it off yourself, malware may have.",
        )];
        list.push(found(
            "antivirus",
            "off",
            "Windows Defender is turned off",
            "Real-time protection does not check new files.",
            fix,
        ));
    }
    if status["AMRunningMode"] == "Normal"
        && status["AntivirusSignatureAge"].as_u64().is_some_and(|d| d > 7 && d < 60_000)
    {
        list.push(found(
            "updates",
            "defender",
            "Windows Defender is out of date",
            format!("Its virus list is {} days old.", status["AntivirusSignatureAge"]),
            vec![Fix::text("Run Windows Update.")],
        ));
    }
    let off = words("firewall");
    if !off.is_empty() {
        list.push(found(
            "firewall",
            off.join(","),
            "The Windows firewall is off",
            format!("It is off for: {}.", off.join(", ")),
            vec![Fix::text(
                "Turn it on in Windows Security > Firewall & network protection, unless another firewall does the job.",
            )],
        ));
    }
    list
}

#[cfg(target_os = "macos")]
fn hourly() -> Vec<Found> {
    let ask = |program: &str, arg: &str| run(program, &[arg], Duration::from_secs(10)).unwrap_or_default();
    let mut list = Vec::new();
    if ask("/usr/sbin/spctl", "--status").contains("disabled") {
        list.push(found(
            "gatekeeper",
            "off",
            "Gatekeeper is off",
            "macOS no longer checks where programs come from.",
            vec![Fix::command("Turn it on.", "sudo spctl --master-enable")],
        ));
    }
    if ask("/usr/libexec/ApplicationFirewall/socketfilterfw", "--getglobalstate").contains("disabled") {
        list.push(found(
            "note",
            "firewall",
            "The firewall is off",
            "macOS ships it that way.",
            vec![Fix::text("Turn it on in System Settings > Network > Firewall if you use networks you do not trust.")],
        ));
    }
    list
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn hourly() -> Vec<Found> {
    Vec::new()
}

#[cfg(any(target_os = "linux", test))]
fn security_updates(apt: &str) -> Vec<String> {
    apt.lines().filter(|l| l.contains("-security")).filter_map(|l| l.split('/').next()).map(String::from).collect()
}

/// Wrong passwords per address, and whether one worked afterwards.
#[cfg(any(target_os = "linux", test))]
fn logins(journal: &str) -> BTreeMap<String, (u32, bool)> {
    let mut all: BTreeMap<String, (u32, bool)> = BTreeMap::new();
    for line in journal.lines() {
        let from = || line.split(" from ").nth(1).and_then(|r| r.split_whitespace().next()).map(String::from);
        // "Invalid user" is followed by "Failed password for invalid user".
        if line.starts_with("Failed ") {
            if let Some(ip) = from() {
                all.entry(ip).or_default().0 += 1;
            }
        } else if line.starts_with("Accepted ")
            && let Some(e) = from().and_then(|ip| all.get_mut(&ip))
        {
            e.1 |= e.0 >= 10;
        }
    }
    all
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::util::read;

    const MINERS: [&str; 18] = [
        "xmrig",
        "xmr-stak",
        "kinsing",
        "kdevtmpfsi",
        "minerd",
        "cpuminer",
        "ethminer",
        "nbminer",
        "lolminer",
        "t-rex",
        "gminer",
        "phoenixminer",
        "nanominer",
        "teamredminer",
        "cgminer",
        "bfgminer",
        "srbminer-multi",
        "xmrigdaemon",
    ];
    const KERNEL: [&str; 7] = ["kworker/", "kthreadd", "ksoftirqd", "migration/", "rcu_", "kswapd", "khugepaged"];

    pub fn quick(look: &Look, memory: &mut Memory, list: &mut Vec<Found>) {
        let online: HashSet<u32> = look
            .sockets
            .iter()
            .filter(|s| !s.local.ip().is_loopback())
            .flat_map(|s| s.owners.iter().map(|o| o.0))
            .collect();
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            let at = entry.path();
            let Ok(cmdline) = std::fs::read(at.join("cmdline")) else { continue };
            if cmdline.is_empty() {
                continue; // A real part of the kernel.
            }
            let name = read(at.join("comm")).unwrap_or_default();
            let args: Vec<String> =
                cmdline.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
            let exe = std::fs::read_link(at.join("exe")).ok().map(|p| p.to_string_lossy().into_owned());
            if let Some(f) = process(pid, &name, &args, exe.as_deref(), online.contains(&pid)) {
                list.push(f);
            }
        }
        router(memory, list);
        let resets = snmp(&std::fs::read_to_string("/proc/net/snmp").unwrap_or_default());
        if let Some((old, new)) = std::mem::replace(&mut memory.resets, resets).zip(resets)
            && new.saturating_sub(old) > 300
        {
            list.push(found(
                "probed",
                "ports",
                "Many connections to closed ports",
                format!("{} attempts were turned away within seconds. Someone may be scanning this PC for open ports. A program on this PC that keeps asking for a stopped service looks the same.", new - old),
                vec![Fix::text("Check under “Open ports” that nothing is open that should not be.")],
            ));
        }
    }

    pub fn process(pid: u32, name: &str, args: &[String], exe: Option<&str>, online: bool) -> Option<Found> {
        let first = args.first().map(String::as_str).unwrap_or("");
        let base = first.rsplit('/').next().unwrap_or(first).to_lowercase();
        if KERNEL.iter().any(|k| name.starts_with(k) || first.trim_start_matches('[').starts_with(k)) {
            let detail = format!(
                "Process {pid} calls itself {first}, like a part of the Linux kernel, but it is an ordinary program{}.",
                exe.map(|e| format!(": {e}")).unwrap_or_default()
            );
            return Some(found("disguised", pid, "A program poses as part of the system", detail, end_it(pid)));
        }
        let pool = args.iter().any(|a| a.contains("stratum+tcp://") || a.contains("stratum+ssl://"));
        if pool || MINERS.contains(&name.to_lowercase().as_str()) || MINERS.contains(&base.as_str()) {
            let detail = format!(
                "{name} (process {pid}) uses this PC to earn cryptocurrency. Fine if it is yours. If not, someone else gets the money and you pay for the power."
            );
            return Some(found("miner", name, "A cryptocurrency miner is running", detail, end_it(pid)));
        }
        let exe = exe?;
        let deleted = exe.ends_with(" (deleted)");
        let path = exe.trim_end_matches(" (deleted)");
        let memory_only = path.starts_with("/memfd:") && !path.contains("runc");
        let temporary = ["/tmp/", "/var/tmp/", "/dev/shm/"].iter().any(|t| path.starts_with(t))
            && !path.starts_with("/tmp/.mount_");
        if memory_only || temporary && deleted {
            let how = if memory_only { "exists only in memory" } else { "deleted its own file after it started" };
            let detail = format!(
                "{name} (process {pid}) {how}{}. Malware does this so that no scanner finds it. Some installers and developer tools do it as well.",
                if online { ", and it uses the network" } else { "" }
            );
            return Some(found(
                "hidden-program",
                format!("{name}:{path}"),
                "A program hides its file",
                detail,
                end_it(pid),
            ));
        }
        if temporary && online {
            let detail = format!(
                "{name} (process {pid}) runs from {path} and uses the network. Programs rarely live in temporary folders, but downloads by malware often do."
            );
            return Some(found(
                "temporary",
                path,
                "A program runs from a temporary folder",
                detail,
                vec![
                    Fix::text("If you or a tool of yours put it there, mark it as expected."),
                    Fix::command(
                        "See what it is and who started it.",
                        format!("ps -o pid,ppid,user,lstart,args -p {pid}"),
                    ),
                ],
            ));
        }
        None
    }

    /// How often this PC turned a connection away.
    fn snmp(text: &str) -> Option<u64> {
        let mut tcp = text.lines().filter_map(|l| l.strip_prefix("Tcp: "));
        let at = tcp.next()?.split(' ').position(|n| n == "OutRsts")?;
        tcp.next()?.split(' ').nth(at)?.parse().ok()
    }

    /// Default routers from /proc/net/route: network card and address.
    pub fn routers(text: &str) -> Vec<(String, String)> {
        let one = |l: &str| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let ip = u32::from_str_radix(f.get(2)?, 16).ok()?;
            (f[1] == "00000000" && ip != 0)
                .then(|| (f[0].to_string(), std::net::Ipv4Addr::from(ip.to_le_bytes()).to_string()))
        };
        text.lines().skip(1).filter_map(one).collect()
    }

    fn router(memory: &mut Memory, list: &mut Vec<Found>) {
        let arp = std::fs::read_to_string("/proc/net/arp").unwrap_or_default();
        for (card, ip) in routers(&std::fs::read_to_string("/proc/net/route").unwrap_or_default()) {
            let entry = arp
                .lines()
                .map(|l| l.split_whitespace().collect::<Vec<_>>())
                .find(|f| f.first() == Some(&ip.as_str()) && f.last() == Some(&card.as_str()));
            let Some(mac) = entry.and_then(|f| f.get(3).map(|m| m.to_string())).filter(|m| m != "00:00:00:00:00:00")
            else {
                continue;
            };
            // Joining another network may bring a router with the same address.
            let link = read(format!("/sys/class/net/{card}/carrier_changes")).unwrap_or_default();
            let known = memory.routers.entry(card.clone()).or_insert_with(|| (ip.clone(), link.clone(), mac.clone()));
            if known.0 != ip || known.1 != link {
                *known = (ip, link, mac);
            } else if known.2 != mac {
                list.push(found(
                    "gateway",
                    format!("{ip}:{mac}"),
                    "The router changed its identity",
                    format!("{ip} on {card} had the hardware address {} and now has {mac}, without a new connection. Another device may be posing as the router to read your traffic. A replaced router, or a mesh with several units, looks the same.", known.2),
                    vec![Fix::text("In a network you do not trust, disconnect or use a VPN."), Fix::text("At home, compare the address with the label on your router.")],
                ));
            }
        }
    }

    pub fn slow(look: &Look, list: &mut Vec<Found>) {
        // `cat` leaves the text of the message only.
        let ssh = look.listening.iter().any(|l| l.port == 22 || l.program.starts_with("ssh"));
        if ssh {
            let args =
                ["-q", "-o", "cat", "--no-pager", "--since", "10 min ago", "_COMM=sshd", "+", "_COMM=sshd-session"];
            let journal = run("journalctl", &args, Duration::from_secs(10)).unwrap_or_default();
            for (ip, (failed, inside)) in logins(&journal).into_iter().filter(|(_, (n, _))| *n >= 10) {
                list.push(if inside {
                    found(
                        "break-in",
                        &ip,
                        "Someone logged in after many wrong passwords",
                        format!("{ip} tried {failed} wrong passwords in 10 minutes, and then one worked."),
                        vec![
                            Fix::command("See who is logged in.", "who"),
                            Fix::text(
                                "If that was not you, disconnect the PC and change your passwords from another device.",
                            ),
                        ],
                    )
                } else {
                    found(
                        "guessing",
                        &ip,
                        "Someone is guessing passwords",
                        format!("{ip} tried {failed} wrong passwords over SSH in the last 10 minutes. None worked."),
                        vec![
                            Fix::text("Allow SSH logins with keys only, or only through a VPN."),
                            Fix::command("Lock out addresses that keep guessing.", "sudo apt install fail2ban"),
                        ],
                    )
                });
            }
            if ssh_setting("permitrootlogin").as_deref() == Some("yes") {
                list.push(found(
                    "ssh",
                    "root",
                    "SSH lets the administrator log in with a password",
                    "Attackers know the name root, so only the password is left to guess.",
                    vec![Fix::text(
                        "Set PermitRootLogin to prohibit-password in /etc/ssh/sshd_config and restart SSH.",
                    )],
                ));
            }
        }
        for line in std::fs::read_to_string("/etc/passwd").unwrap_or_default().lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.get(2) == Some(&"0") && f[0] != "root" {
                list.push(found(
                    "administrator",
                    f[0],
                    format!("{} has all rights of the administrator", f[0]),
                    "Normally only root has the user number 0. Intruders add such accounts to come back.",
                    vec![Fix::text("If you do not know the account, treat this PC as broken into.")],
                ));
            }
        }
        for i in look.interfaces.iter().filter(|i| i.medium != Medium::Virtual) {
            let at = PathBuf::from("/sys/class/net").join(&i.name);
            let flags = read(at.join("flags"))
                .and_then(|f| u32::from_str_radix(f.trim_start_matches("0x"), 16).ok())
                .unwrap_or(0);
            if flags & 0x100 != 0 && !at.join("master").exists() {
                list.push(found("listening-in", &i.name, format!("Something records the traffic on {}", i.name), "The network card passes on all traffic it sees. Wireshark, tcpdump and virtual machines do this, and so do programs that spy on a network.", vec![Fix::command("Show which programs do it.", "sudo ss -0pb")]));
            }
        }
        let firewall = read("/etc/ufw/ufw.conf").is_some_and(|t| t.lines().any(|l| l.trim() == "ENABLED=no"))
            && !Path::new("/run/firewalld").exists();
        if firewall && look.listening.iter().any(|l| !l.from.is_empty()) {
            list.push(found("note", "firewall", "No firewall is on", "Every port under “Open ports” can be reached by other devices in the same network. Your router normally keeps out the internet.", vec![Fix::text("If you log in to this PC over the network, allow that first, or you lock yourself out."), Fix::command("Turn on Ubuntu's firewall.", "sudo ufw enable")]));
        }
    }

    /// The first mention counts, and included files come first.
    fn ssh_setting(name: &str) -> Option<String> {
        let mut files: Vec<PathBuf> =
            std::fs::read_dir("/etc/ssh/sshd_config.d").into_iter().flatten().flatten().map(|f| f.path()).collect();
        files.sort();
        files.push("/etc/ssh/sshd_config".into());
        let text: String = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect::<Vec<_>>().join("\n");
        let mut found = text.lines().filter_map(|l| l.trim().split_once(char::is_whitespace));
        found.find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_lowercase())
    }

    #[test]
    fn suspicious_processes() {
        let check = |name: &str, args: &str, exe: Option<&str>, online| {
            let args: Vec<String> = args.split(' ').map(String::from).collect();
            process(5, name, &args, exe, online).map(|f| f.check)
        };
        assert_eq!(check("kworker/0:1", "[kworker/0:1]", None, false), Some("disguised"));
        assert_eq!(check("x", "[kworker/u8:2-events]", Some("/home/a/x"), false), Some("disguised"));
        assert_eq!(check("python3", "python3 a.py -o stratum+tcp://pool:3333", None, true), Some("miner"));
        assert_eq!(check("XMRig", "./xmrig", None, true), Some("miner"));
        assert_eq!(check("a", "/tmp/a", Some("/tmp/a (deleted)"), false), Some("hidden-program"));
        assert_eq!(check("a", "a", Some("/memfd:x (deleted)"), false), Some("hidden-program"));
        assert_eq!(check("runc", "runc init", Some("/memfd:runc_cloned:/proc/self/exe (deleted)"), false), None);
        assert_eq!(check("a", "/tmp/a", Some("/tmp/a"), true), Some("temporary"));
        assert_eq!(check("a", "/tmp/a", Some("/tmp/a"), false), None);
        assert_eq!(check("App", "/tmp/.mount_App/App", Some("/tmp/.mount_App/App"), true), None);
        assert_eq!(
            check("firefox", "/usr/lib/firefox", Some("/usr/lib/firefox (deleted)"), true),
            None,
            "updated while open"
        );
    }

    #[test]
    fn network_files() {
        let route = "Iface\tDestination\tGateway\nwlan0\t00000000\t0101A8C0\t0003\nwlan0\t0001A8C0\t00000000\t0001\n";
        assert_eq!(routers(route), [("wlan0".to_string(), "192.168.1.1".to_string())]);
        assert_eq!(snmp("Ip: a\nIp: 1\nTcp: InSegs OutRsts\nTcp: 5 42\n"), Some(42));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{Listener, Socket, tests::lan};

    fn socket(state: State, local: &str, remote: &str, owners: &[(u32, u32)]) -> Socket {
        Socket {
            udp: false,
            state,
            local: local.parse().unwrap(),
            remote: remote.parse().ok(),
            owners: owners.to_vec(),
            name: None,
            bytes: None,
        }
    }

    fn checks(sockets: &[Socket], listening: &[Listener], names: &[(u32, &str)]) -> Vec<&'static str> {
        let (interfaces, names) = (lan(), names.iter().map(|(p, n)| (*p, n.to_string())).collect());
        let look = Look { sockets, interfaces: &interfaces, names: &names, listening };
        let mut list = Vec::new();
        remote_shells(&look, &mut list);
        scanning(&look, &mut list);
        exposed(&look, &mut list);
        list.iter().map(|f| f.check).collect()
    }

    #[test]
    fn shells_on_a_connection() {
        let names = [(5, "bash"), (6, "inline code (python)"), (7, "curl"), (8, "bash in web")];
        let to = |pid, fds: &[u32]| {
            let owners: Vec<_> = fds.iter().map(|f| (pid, *f)).collect();
            checks(&[socket(State::Open, "192.168.1.5:4000", "6.6.6.6:4444", &owners)], &[], &names)
        };
        assert_eq!(to(5, &[0, 1, 2]), ["remote-shell"]);
        assert_eq!(to(6, &[0, 1, 2, 3]), ["remote-shell"]);
        assert_eq!(to(8, &[0]), ["remote-shell"]);
        assert!(to(5, &[63]).is_empty(), "a script may open connections");
        assert!(to(6, &[3]).is_empty());
        assert!(to(7, &[0, 1]).is_empty());
    }

    #[test]
    fn searching_the_network() {
        let to = |n: u8, same: bool| -> Vec<Socket> {
            (1..=n)
                .map(|i| {
                    socket(
                        State::Trying,
                        "192.168.1.5:4000",
                        &format!("10.0.0.{i}:{}", if same { 445 } else { 1000 + u16::from(i) }),
                        &[(5, 9)],
                    )
                })
                .collect()
        };
        assert_eq!(checks(&to(20, true), &[], &[(5, "worm")]), ["scanning"]);
        assert!(checks(&to(19, true), &[], &[]).is_empty());
        assert!(checks(&to(40, false), &[], &[]).is_empty(), "file sharing uses many ports");
    }

    #[test]
    fn open_services() {
        let l = |port, from: &[&str]| Listener {
            program: "x".into(),
            udp: false,
            port,
            service: None,
            from: from.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(
            checks(&[], &[l(6379, &["wlan0"]), l(2375, &["wlan0", "tailscale0"])], &[]),
            ["exposed", "open-control"]
        );
        assert!(checks(&[], &[l(6379, &[]), l(3389, &["tailscale0"]), l(443, &["wlan0"])], &[]).is_empty());
    }

    #[test]
    fn password_guessing() {
        let mut text = "Failed password for invalid user a from 6.6.6.6 port 1 ssh2\n".repeat(12);
        text += "Failed password for me from 192.168.1.9 port 1 ssh2\nAccepted password for me from 192.168.1.9 port 1 ssh2\n";
        let l = logins(&text);
        assert_eq!((l["6.6.6.6"], l["192.168.1.9"]), ((12, false), (1, false)));
        text += "Accepted password for me from 6.6.6.6 port 1 ssh2\n";
        assert_eq!(logins(&text)["6.6.6.6"], (12, true));
        assert_eq!(
            security_updates("Listing...\nopenssl/noble-security 3.1 amd64\nvim/noble-updates 9 amd64\n"),
            ["openssl"]
        );
    }

    #[test]
    fn windows_protection() {
        let v = serde_json::json!({"status": {"AMRunningMode": "Normal", "RealTimeProtectionEnabled": false, "AntivirusSignatureAge": 9}, "threats": ["Trojan:X"], "firewall": ["Public"]});
        assert_eq!(
            defender(&v).iter().map(|f| f.check).collect::<Vec<_>>(),
            ["antivirus", "antivirus", "updates", "firewall"]
        );
        let other = serde_json::json!({"status": {"AMRunningMode": "Passive Mode", "RealTimeProtectionEnabled": false}, "threats": [], "firewall": []});
        assert!(defender(&other).is_empty() && defender(&serde_json::json!({"status": null})).is_empty());
    }

    #[test]
    fn findings_live_and_are_accepted() {
        let dir = std::env::temp_dir().join(format!("system-monitor-security-{}", std::process::id()));
        let f = || vec![found("miner", "x", "t", "d", vec![])];
        let count = |g: &Guard| g.readings().iter().find(|r| r.id == "security/serious/miner").unwrap().value;
        let mut g = Guard::open(&dir);
        g.memory.startup = BTreeMap::from([("a".into(), "1".into())]);
        g.update(1000, f());
        assert_eq!((g.shown().len(), count(&g)), (1, 1.0), "the first look at startup programs is the baseline");
        g.expect("miner:x", true).unwrap();
        assert!(g.expect("miner:y", true).is_err());
        assert_eq!(count(&g), 0.0);
        let mut g = Guard::open(&dir);
        g.memory.startup = BTreeMap::from([("a".into(), "2".into()), ("b".into(), "1".into())]);
        g.update(2000, f());
        assert_eq!(count(&g), 0.0, "still accepted after a restart");
        assert_eq!(g.readings().last().unwrap().value, 2.0, "one changed, one new");
        g.update(3000, vec![]);
        assert!(g.shown().iter().any(|s| s.key == "miner:x" && s.ended == Some(3000)));
        g.update(3000 + 25 * 3_600_000, vec![]);
        assert!(!g.shown().iter().any(|s| s.key == "miner:x"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
