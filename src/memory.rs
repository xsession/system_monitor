//! Who holds the memory, how much of it and since when; and how to get it back:
//! ask a model server to unload, or end the process.

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, UpdateKind};

use crate::providers::ProcessInfo;

/// Tells since when a program holds at least what it holds now.
///
/// Every step is a moment and the least that was held ever since. Steps rise
/// both in time and in size, so a program that keeps growing has the most.
#[derive(Debug, Clone, Default)]
pub struct Course(Vec<(u64, u64)>);

impl Course {
    pub fn add(&mut self, now: u64, bytes: u64) {
        let mut since = now;
        while let Some((time, _)) = self.0.pop_if(|(_, least)| *least >= bytes) {
            since = time;
        }
        // Small changes are not worth a step of their own, which also bounds the list.
        if self.0.last().is_none_or(|(_, least)| bytes > least + least / 20) {
            self.0.push((since, bytes));
        }
    }

    /// Since when nine tenths of the present amount are held.
    pub fn since(&self, bytes: u64) -> Option<u64> {
        self.0.iter().find(|(_, least)| *least >= bytes / 10 * 9).or(self.0.last()).map(|s| s.0)
    }
}

/// The memory of one graphics card. `programs` pairs process ids with bytes.
#[derive(Debug, Clone, Default)]
pub struct Card {
    pub key: String,
    pub name: String,
    pub total: u64,
    pub used: u64,
    pub programs: Vec<(u32, u64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Held {
    pub bytes: u64,
    pub since: u64,
    /// False if it was already held when the monitor started, so it may be longer.
    pub sure: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OnCard {
    pub card: String,
    #[serde(flatten)]
    pub held: Held,
}

#[derive(Debug, Clone, Serialize)]
pub struct Holder {
    pub pid: u32,
    /// Start of the process, in seconds since 1970.
    pub started: u64,
    pub name: String,
    pub group: String,
    pub container: bool,
    /// Whether the monitor may end it.
    pub own: bool,
    pub ram: Held,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap: Option<u64>,
    pub cards: Vec<OnCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Part {
    pub key: &'static str,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CardView {
    pub key: String,
    pub name: String,
    pub total: u64,
    pub used: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct View {
    pub time: u64,
    /// When the monitor began to watch.
    pub began: u64,
    pub total: u64,
    /// What is not held by a single program: shared, kernel, cache, other and free.
    pub parts: Vec<Part>,
    pub holders: Vec<Holder>,
    /// Programs too small to list.
    pub small: Small,
    pub cards: Vec<CardView>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Small {
    pub count: usize,
    pub bytes: u64,
}

/// Divide the memory into what programs hold themselves and the rest.
/// `meminfo` is Linux's own account; other systems only tell what is available.
pub fn parts(total: u64, available: u64, programs: u64, meminfo: Option<&str>) -> Vec<Part> {
    let part = |key, bytes| Part { key, bytes };
    let mut list = Vec::new();
    if let Some(text) = meminfo {
        let get = |name: &str| {
            let line = text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':'));
            line.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024
        };
        let shared = get("Shmem");
        list.push(part("shared", shared));
        list.push(part("kernel", get("SUnreclaim") + get("KernelStack") + get("PageTables")));
        list.push(part("cache", (get("Cached") + get("Buffers") + get("SReclaimable")).saturating_sub(shared)));
        list.push(part("free", get("MemFree")));
    } else {
        list.push(part("free", available));
    }
    let known = programs + list.iter().map(|p| p.bytes).sum::<u64>();
    list.push(part("other", total.saturating_sub(known)));
    list.retain(|p| p.bytes > 0);
    list
}

// ---------------------------------------------------------------- end a process

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct End {
    pub pid: u32,
    /// Guards against a new process that got the same number.
    pub started: u64,
    /// At once, without letting it save anything.
    #[serde(default)]
    pub force: bool,
}

fn look(system: &mut sysinfo::System, pids: &[Pid]) {
    let kind = ProcessRefreshKind::nothing().with_user(UpdateKind::Always).without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(pids), true, kind);
}

/// Whether the user of the monitor may decide about a process of `user`. A
/// monitor run by root looks after the people's programs, not the system's.
pub fn may_end(user: Option<&sysinfo::Uid>, own: Option<&sysinfo::Uid>) -> bool {
    let (Some(user), Some(own)) = (user, own) else { return false };
    #[cfg(unix)]
    if **own == 0 {
        return **user >= 1000 && **user != 65534;
    }
    user == own
}

/// End a process and say whether it is gone. Asks it to close, unless forced.
pub fn end(e: End) -> Result<bool> {
    let mut system = sysinfo::System::new()?;
    let (pid, me) = (Pid::from_u32(e.pid), Pid::from_u32(std::process::id()));
    ensure!(pid != me, "that is System Monitor itself");
    // Whatever started the monitor would take it along.
    let mut above = Some(me);
    let mut steps = 0;
    while let Some(p) = above.filter(|_| steps < 64) {
        steps += 1;
        look(&mut system, &[p]);
        above = system.process(p).and_then(|p| p.parent());
        ensure!(above != Some(pid), "System Monitor runs inside that program, so it cannot end it");
    }
    look(&mut system, &[pid, me]);
    let own = system.process(me).and_then(|p| p.user_id()).cloned();
    let Some(process) = system.process(pid).filter(|p| p.start_time() == e.started) else {
        bail!("that process has already ended");
    };
    ensure!(may_end(process.user_id(), own.as_ref()), "that process belongs to the system or to another user");
    let sent = match e.force {
        true => process.kill(),
        false => match process.kill_with(Signal::Term) {
            Some(sent) => sent,
            // Windows has no such signal; this closes the windows of a program.
            None => crate::util::run("taskkill", &["/PID", &e.pid.to_string()], Duration::from_secs(5)).is_ok(),
        },
    };
    if !sent && !e.force {
        return Ok(false);
    }
    ensure!(sent, "the system refused to end it");
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        look(&mut system, &[pid]);
        let gone = |p: &sysinfo::Process| p.start_time() != e.started || p.status() == sysinfo::ProcessStatus::Zombie;
        if system.process(pid).is_none_or(gone) {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---------------------------------------------------------------- unload models

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Server {
    Ollama,
    ComfyUi,
}

/// Something a local model server can let go of without being ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    pub server: Server,
    pub url: String,
    /// None means everything it has loaded.
    pub name: Option<String>,
    pub vram: u64,
    pub ram: u64,
    /// The processes that hold it.
    pub pids: Vec<u32>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(2))).proxy(None).build().into()
}

fn get(url: &str) -> Result<Value> {
    Ok(agent().get(url).call()?.body_mut().read_json()?)
}

/// What Ollama's list of running models says.
fn ollama(url: &str, answer: &Value) -> Vec<Model> {
    let list = answer["models"].as_array().into_iter().flatten();
    list.filter_map(|m| {
        let (size, vram) = (m["size"].as_u64().unwrap_or(0), m["size_vram"].as_u64().unwrap_or(0));
        Some(Model {
            server: Server::Ollama,
            url: url.into(),
            name: Some(m["name"].as_str()?.into()),
            vram,
            ram: size.saturating_sub(vram),
            pids: Vec::new(),
        })
    })
    .collect()
}

/// What ComfyUI's own account of its cards says. None if it is another program.
fn comfy(url: &str, answer: &Value) -> Option<Model> {
    answer["system"]["comfyui_version"].as_str()?;
    let cards = answer["devices"].as_array()?.iter().filter(|d| d["type"] != "cpu");
    let vram = cards.filter_map(|d| d["torch_vram_total"].as_u64()).sum();
    Some(Model { server: Server::ComfyUi, url: url.into(), name: None, vram, ram: 0, pids: Vec::new() })
}

/// Ask the model servers on this PC what they have loaded. `listening` are the
/// programs with an open port. No other machine is contacted.
pub fn models(processes: &[ProcessInfo], listening: &[(String, u16)]) -> Vec<Model> {
    let mut out = Vec::new();
    for (word, usual, path) in [("ollama", 11434, "/api/ps"), ("comfy", 8188, "/system_stats")] {
        let named = |label: &str| label.to_lowercase().contains(word);
        let pids: Vec<u32> = processes.iter().filter(|p| named(&p.label())).map(|p| p.pid).collect();
        let mut ports: Vec<u16> = listening.iter().filter(|(name, _)| named(name)).map(|l| l.1).collect();
        // Without a program of that name, its usual port belongs to something else.
        if !pids.is_empty() {
            ports.push(usual);
        }
        ports.sort_unstable();
        ports.dedup();
        for port in ports.into_iter().take(4) {
            let url = format!("http://127.0.0.1:{port}");
            let Ok(answer) = get(&format!("{url}{path}")) else { continue };
            let found =
                if word == "ollama" { ollama(&url, &answer) } else { comfy(&url, &answer).into_iter().collect() };
            let found = found.into_iter().filter(|m| m.vram + m.ram > 0);
            out.extend(found.map(|m| Model { pids: pids.clone(), ..m }));
        }
    }
    out
}

/// Ask the server to let go of it. It finishes what it is working on first.
pub fn unload(m: &Model) -> Result<()> {
    let (path, body) = match (m.server, &m.name) {
        (Server::Ollama, Some(name)) => ("/api/generate", json!({ "model": name, "keep_alive": 0 })),
        (Server::Ollama, None) => bail!("name the model to unload"),
        (Server::ComfyUi, _) => ("/free", json!({ "unload_models": true, "free_memory": true })),
    };
    agent().post(format!("{}{path}", m.url)).send_json(body).context("the model server refused to unload")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_course_knows_since_when_something_is_held() {
        let mut c = Course::default();
        c.add(10, 100);
        c.add(20, 1000);
        c.add(30, 990);
        c.add(40, 1010);
        assert_eq!(c.since(1010), Some(20), "small changes do not count");
        c.add(50, 5000);
        assert_eq!(c.since(5000), Some(50));
        // Gave it back: what is left was held since before.
        c.add(60, 1000);
        assert_eq!(c.since(1000), Some(20));
        c.add(70, 0);
        c.add(80, 1000);
        assert_eq!(c.since(1000), Some(80), "freed in between");
        assert_eq!(Course::default().since(1), None);
    }

    #[test]
    fn a_course_stays_short() {
        let mut c = Course::default();
        for i in 0..100_000 {
            c.add(i, i << 20);
        }
        assert!(c.0.len() < 300, "{}", c.0.len());
    }

    #[test]
    fn all_memory_is_accounted_for() {
        let text = "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 10 kB\nCached: 300 kB\nSwapCached: 9 kB\nShmem: 50 kB\nSReclaimable: 40 kB\nSUnreclaim: 30 kB\nKernelStack: 5 kB\nPageTables: 5 kB\n";
        let list = parts(1000 << 10, 0, 400 << 10, Some(text));
        let get = |key| list.iter().find(|p| p.key == key).map(|p| p.bytes >> 10);
        assert_eq!(
            [get("shared"), get("kernel"), get("cache"), get("free")],
            [Some(50), Some(40), Some(300), Some(100)]
        );
        assert_eq!(get("other"), Some(110));
        assert_eq!(parts(100, 30, 60, None), [Part { key: "free", bytes: 30 }, Part { key: "other", bytes: 10 }]);
        // Programs may add up to more than there is.
        assert_eq!(parts(100, 30, 90, None), [Part { key: "free", bytes: 30 }]);
    }

    #[test]
    fn reads_what_model_servers_hold() {
        let a = json!({ "models": [{ "name": "llama3:8b", "size": 6000, "size_vram": 5000 }, { "size": 1 }] });
        let m = ollama("http://127.0.0.1:1", &a);
        assert_eq!((m.len(), m[0].name.as_deref(), m[0].vram, m[0].ram), (1, Some("llama3:8b"), 5000, 1000));
        let a = json!({ "system": { "comfyui_version": "0.3" }, "devices": [{ "type": "cuda", "torch_vram_total": 7 }, { "type": "cpu", "torch_vram_total": 9 }] });
        assert_eq!(comfy("u", &a).unwrap().vram, 7);
        assert!(comfy("u", &json!({ "system": {} })).is_none(), "another program on that port");
    }

    #[test]
    fn a_model_server_is_asked_and_told_to_unload() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let told = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for body in
                [r#"{"system":{"comfyui_version":"1"},"devices":[{"type":"cuda","torch_vram_total":42}]}"#, "{}"]
            {
                let (mut s, _) = server.accept().unwrap();
                let mut text = String::new();
                while !text.contains("\r\n\r\n") || (text.starts_with("POST") && !text.ends_with('}')) {
                    let mut some = [0; 2048];
                    let n = s.read(&mut some).unwrap();
                    text += &String::from_utf8_lossy(&some[..n]);
                }
                write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                asked.push(text);
            }
            asked
        });
        // No process of that name, so the usual port is left alone.
        let found = models(&[], &[("ComfyUI/main.py (python)".into(), port)]);
        assert_eq!((found.len(), found[0].vram), (1, 42));
        unload(&found[0]).unwrap();
        let told: Vec<String> = told.join().unwrap().iter().map(|t| t.replace(": ", ":")).collect();
        assert!(told[0].starts_with("GET /system_stats"));
        assert!(told[1].starts_with("POST /free") && told[1].contains("\"unload_models\":true"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ends_only_the_process_that_was_meant() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id();
        let mut s = sysinfo::System::new().unwrap();
        look(&mut s, &[Pid::from_u32(pid)]);
        let started = s.process(Pid::from_u32(pid)).unwrap().start_time();
        let told = |pid, started| end(End { pid, started, force: false });
        assert!(told(pid, started + 100).unwrap_err().to_string().contains("already ended"));
        assert!(child.try_wait().unwrap().is_none(), "still runs");
        assert!(told(pid, started).unwrap());
        assert!(!child.wait().unwrap().success());
        assert!(told(std::process::id(), 0).unwrap_err().to_string().contains("itself"));
        let parent = std::os::unix::process::parent_id();
        assert!(told(parent, 0).unwrap_err().to_string().contains("inside"));
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            look(&mut s, &[Pid::from_u32(1)]);
            if let Some(first) = s.process(Pid::from_u32(1)) {
                assert!(told(1, first.start_time()).is_err());
            }
        }
    }

    /// A program that ignores the request can still be ended by force.
    #[cfg(target_os = "linux")]
    #[test]
    fn force_ends_what_does_not_listen() {
        let script = "trap '' TERM; echo ready; while :; do sleep 0.05; done";
        let mut child =
            std::process::Command::new("sh").args(["-c", script]).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        let mut s = sysinfo::System::new().unwrap();
        let pid = child.id();
        look(&mut s, &[Pid::from_u32(pid)]);
        let started = s.process(Pid::from_u32(pid)).unwrap().start_time();
        assert!(!end(End { pid, started, force: false }).unwrap());
        assert!(end(End { pid, started, force: true }).unwrap());
        child.wait().unwrap();
    }
}
