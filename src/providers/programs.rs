//! What is really running behind names such as "python" or "docker": the script
//! of an interpreter, and the container a process belongs to.
//!
//! Only names leave this file. Command lines may hold passwords, so they are
//! never shown or stored.

use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::Serialize;

use super::ProcessInfo;
#[cfg(target_os = "linux")]
use crate::{hub::lock, util::run};

/// Programs that run other people's programs.
const RUNTIMES: [&str; 16] = [
    "python",
    "node",
    "java",
    "ruby",
    "perl",
    "php",
    "dotnet",
    "deno",
    "bun",
    "Rscript",
    "julia",
    "bash",
    "sh",
    "zsh",
    "pwsh",
    "powershell",
];

/// Script names that say nothing without their folder.
const VAGUE: [&str; 11] =
    ["main", "__main__", "app", "index", "run", "server", "start", "manage", "test", "train", "cli"];

/// The last part of a path, with either kind of slash.
fn base(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)
}

/// "python" for "/usr/bin/python3.12" or "pythonw.exe".
pub fn runtime(program: &str) -> Option<&'static str> {
    let name = base(program).trim_start_matches('-');
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let name = if matches!(name, "pythonw" | "pypy") { "python" } else { name };
    RUNTIMES.into_iter().find(|r| r.eq_ignore_ascii_case(name))
}

#[derive(Debug, PartialEq)]
pub enum Work {
    /// A script, module or jar, as written on the command line.
    Script(String),
    /// A name that is ready to show.
    Named(String),
    /// Code given on the command line. Its text stays private.
    Inline,
    /// A helper process started by Python's multiprocessing.
    Worker,
}

/// What an interpreter was told to run. None when it waits for input.
pub fn work(runtime: &str, args: &[String]) -> Option<Work> {
    let mut rest = args.iter().skip(1).map(String::as_str);
    let script = loop {
        let a = rest.next()?;
        match runtime {
            "python" => match a {
                "-m" => break rest.next()?.to_string(),
                "-W" | "-X" => _ = rest.next(),
                "-" => return Some(Work::Inline),
                _ if a.starts_with("--") => {}
                _ if a.starts_with('-') && a.ends_with('c') => {
                    let code = rest.next().unwrap_or("");
                    return Some(if code.contains("multiprocessing") { Work::Worker } else { Work::Inline });
                }
                _ if a.starts_with('-') && a.ends_with('m') => break rest.next()?.to_string(),
                _ if a.starts_with('-') => {}
                _ => break a.to_string(),
            },
            "java" => match a {
                "-jar" | "-m" | "--module" => break rest.next()?.to_string(),
                "-cp" | "-classpath" | "--class-path" | "-p" | "--module-path" | "--add-opens" | "--add-exports"
                | "--add-modules" | "--add-reads" => _ = rest.next(),
                _ if a.starts_with('-') || a.starts_with('@') => {}
                // org.example.Server: the class says more than the package.
                _ => break a.rsplit('.').next().unwrap_or(a).to_string(),
            },
            "pwsh" | "powershell" => match a.to_ascii_lowercase().as_str() {
                "-file" | "-f" => break rest.next()?.to_string(),
                "-command" | "-c" | "-encodedcommand" | "-e" | "-ec" => return Some(Work::Inline),
                _ if a.to_ascii_lowercase().ends_with(".ps1") => break a.to_string(),
                _ => {}
            },
            "bash" | "sh" | "zsh" => match a {
                "-o" | "-O" | "--rcfile" | "--init-file" => _ = rest.next(),
                _ if a.starts_with("--") => {}
                _ if a.starts_with('-') && a.contains('c') => return Some(Work::Inline),
                _ if a.starts_with('-') || a.starts_with('+') => {}
                _ => break a.to_string(),
            },
            _ => match a {
                "-r" if runtime == "php" => return Some(Work::Inline),
                "-e" | "-E" | "-p" | "--eval" | "--print" | "-pe" | "-ne" => return Some(Work::Inline),
                "-r" | "--require" | "--import" | "--loader" | "-I" | "-c" | "-d" => _ = rest.next(),
                // deno and bun: the word before the script.
                "run" if matches!(runtime, "deno" | "bun") => {}
                _ if a.starts_with('-') => {}
                _ => break a.to_string(),
            },
        }
    };
    // Launchers such as torchrun: name the script they were given, too.
    if runtime == "python" && !script.ends_with(".py") {
        if script.starts_with("ipykernel") {
            return Some(Work::Named("Jupyter notebook".into()));
        }
        if let Some(inner) = rest.find(|a| a.ends_with(".py")) {
            return Some(Work::Named(format!("{} {}", short(&script, None), short(inner, None))));
        }
    }
    Some(Work::Script(script))
}

/// "train.py", or "mnist/train.py" where the name alone is too common.
fn short(script: &str, folder: Option<&str>) -> String {
    let name = base(script);
    let stem = name.split('.').next().unwrap_or(name);
    let mut parents = script.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).skip(1);
    let parent = parents.find(|p| !matches!(*p, "" | "." | ".." | "bin" | "src" | "dist")).or(folder.map(base));
    let full = match parent.filter(|p| !p.is_empty() && VAGUE.contains(&stem)) {
        Some(p) => format!("{p}/{name}"),
        None => name.to_string(),
    };
    full.chars().filter(|c| !c.is_control()).take(60).collect()
}

/// Fill in `runtime` and `script` from the command line. True for a helper that
/// should carry the name of the script that started it.
pub fn describe(p: &mut ProcessInfo, args: &[String], folder: impl Fn() -> Option<String>) -> bool {
    // Programs may rename themselves, so what was started counts first.
    p.runtime = args.first().and_then(|a| runtime(a)).or_else(|| runtime(&p.name));
    let Some(r) = p.runtime else { return false };
    p.script = match work(r, args) {
        Some(Work::Named(s)) => Some(s),
        Some(Work::Script(s)) => {
            let relative = !s.contains(['/', '\\']) || s.starts_with("./");
            Some(short(&s, folder().filter(|_| relative).as_deref()))
        }
        // Some programs start this way and then name themselves.
        Some(Work::Inline)
            if runtime(&p.name).is_none() && !matches!(p.name.as_str(), "MainThread" | "pt_main_thread") =>
        {
            None
        }
        Some(Work::Inline) => Some("inline code".into()),
        Some(Work::Worker) => return true,
        None => None,
    };
    false
}

/// Everything one program or one container uses.
#[derive(Debug, Clone, Serialize)]
pub struct Group {
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub container: bool,
    /// Whether it helps to look inside.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    pub count: usize,
    pub cpu: f32,
    pub memory: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_memory: Option<u64>,
}

/// Add up processes that belong together.
pub fn group(list: &[ProcessInfo]) -> Vec<Group> {
    fn plus<T: std::ops::Add<Output = T> + Copy>(sum: &mut Option<T>, v: Option<T>) {
        if let Some(v) = v {
            *sum = Some(sum.map_or(v, |s| s + v));
        }
    }
    let mut groups: HashMap<(bool, &str), Group> = HashMap::new();
    for p in list {
        let g = groups.entry((p.container.is_some(), p.group())).or_insert_with(|| Group {
            name: p.group().to_string(),
            container: p.container.is_some(),
            open: false,
            count: 0,
            cpu: 0.0,
            memory: 0,
            disk: None,
            gpu: None,
            gpu_memory: None,
        });
        g.open |= p.container.is_some() || p.script.is_some();
        g.count += 1;
        g.cpu += p.cpu;
        g.memory += p.memory;
        plus(&mut g.disk, p.disk);
        plus(&mut g.gpu, p.gpu);
        plus(&mut g.gpu_memory, p.gpu_memory);
    }
    groups.into_values().collect()
}

/// The engine and id of the container in the contents of /proc/<pid>/cgroup.
#[cfg(target_os = "linux")]
fn container(cgroup: &str) -> Option<(&'static str, String)> {
    for part in cgroup.lines().flat_map(|l| l.splitn(3, ':').nth(2).unwrap_or("").split('/').rev().collect::<Vec<_>>())
    {
        // LXC and Incus use the name itself.
        if let Some(name) = part.strip_prefix("lxc.payload.") {
            return Some(("lxc", name.to_string()));
        }
        let part = part.strip_suffix(".scope").unwrap_or(part);
        let (engine, id) = part.rsplit_once('-').unwrap_or(("", part));
        if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            let podman = engine.starts_with("libpod") || cgroup.contains("libpod");
            let docker = engine == "docker" || cgroup.contains("/docker/");
            return Some((
                if podman {
                    "podman"
                } else if docker {
                    "docker"
                } else {
                    "container"
                },
                id.to_string(),
            ));
        }
    }
    None
}

/// Names of containers. Asking for them takes a moment, so it happens on the side.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct Containers {
    names: Arc<Mutex<HashMap<String, String>>>,
    asked: Option<Instant>,
}

#[cfg(target_os = "linux")]
impl Containers {
    /// Fill in `container` for every process that runs in one.
    pub fn fill(&mut self, list: &mut [ProcessInfo]) {
        let mut unknown: Vec<&'static str> = Vec::new();
        {
            let names = lock(&self.names);
            for p in list {
                let Ok(text) = std::fs::read_to_string(format!("/proc/{}/cgroup", p.pid)) else { continue };
                let Some((engine, id)) = container(&text) else { continue };
                p.container = Some(match names.get(&id) {
                    Some(name) => name.clone(),
                    None if engine == "lxc" => id,
                    None => {
                        unknown.push(engine);
                        format!("{engine} {}", &id[..12])
                    }
                });
            }
        }
        if unknown.is_empty() || self.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        self.asked = Some(Instant::now());
        let names = self.names.clone();
        std::thread::spawn(move || {
            let mut found = HashMap::new();
            if unknown.contains(&"docker") {
                // Naming the socket keeps this on the PC, even if docker is set up for a remote one.
                let user = std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("docker.sock"));
                for socket in [Some("/var/run/docker.sock".into()), user].into_iter().flatten().filter(|s| s.exists()) {
                    ask("docker", &["-H", &format!("unix://{}", socket.display())], &mut found);
                }
            }
            if unknown.contains(&"podman") {
                ask("podman", &[], &mut found);
            }
            if !found.is_empty() {
                *lock(&names) = found;
            }
        });
    }
}

#[cfg(target_os = "linux")]
fn ask(program: &str, options: &[&str], found: &mut HashMap<String, String>) {
    let args = [options, &["ps", "--no-trunc", "--format", "{{.ID}} {{.Names}}"]].concat();
    if let Ok(text) = run(program, &args, Duration::from_secs(10)) {
        found.extend(text.lines().filter_map(|l| l.split_once(' ')).map(|(id, n)| (id.to_string(), n.to_string())));
    }
}

/// The folder a process works in; only known for the user's own.
#[cfg(target_os = "linux")]
pub fn folder(pid: u32) -> Option<String> {
    let at = std::fs::read_link(Path::new("/proc").join(pid.to_string()).join("cwd")).ok()?;
    Some(at.to_string_lossy().into_owned())
}

#[cfg(not(target_os = "linux"))]
pub fn folder(_pid: u32) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(line: &str) -> String {
        let args: Vec<String> = line.split('|').map(String::from).collect();
        let mut p = ProcessInfo { name: "pt_main_thread".into(), ..Default::default() };
        let worker = describe(&mut p, &args, || Some("/home/me/mnist".into()));
        if worker { "worker".into() } else { p.label() }
    }

    #[test]
    fn scripts_are_named() {
        for (line, want) in [
            ("/usr/bin/python3.12|-u|-W|ignore|/x/etl.py|--password=hunter2", "etl.py (python)"),
            ("python|train.py", "mnist/train.py (python)"),
            ("python|./train.py", "mnist/train.py (python)"),
            ("python3|/srv/shop/src/main.py", "shop/main.py (python)"),
            ("python|-m|http.server|8000", "http.server (python)"),
            ("python|-um|pytest", "pytest (python)"),
            ("python|/venv/bin/torchrun|--nproc=2|/x/fit.py|--lr|1", "torchrun fit.py (python)"),
            ("python|-m|ipykernel_launcher|-f|/run/user/kernel.json", "Jupyter notebook (python)"),
            ("python|-c|import secret", "inline code (python)"),
            ("python|-c|from multiprocessing.spawn import spawn_main", "worker"),
            (r"C:\Python\pythonw.exe|C:\jobs\sync.pyw", "sync.pyw (python)"),
            ("node|--max-old-space-size=4096|-r|x.js|/a/shop/index.js", "shop/index.js (node)"),
            ("java|-Xmx1g|-cp|a.jar|org.example.Server|x", "Server (java)"),
            ("java|-jar|/opt/api.jar", "api.jar (java)"),
            ("bash|-c|mysql -psecret", "inline code (bash)"),
            ("/bin/bash|/opt/backup.sh", "backup.sh (bash)"),
            ("powershell.exe|-ExecutionPolicy|Bypass|-File|C:\\x\\sync.ps1", "sync.ps1 (powershell)"),
            ("deno|run|--allow-net|/x/feed.ts", "feed.ts (deno)"),
            ("-bash", "pt_main_thread"),
            ("ffmpeg|-i|secret.mp4", "pt_main_thread"),
        ] {
            assert_eq!(shown(line), want, "{line}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn containers_are_recognised() {
        let id = "9dea53e5596d4d6c148a9dea53e5596d4d6c148a9dea53e5596d4d6c148aabcd";
        let find = |text: String| container(&text);
        assert_eq!(find(format!("0::/system.slice/docker-{id}.scope\n")), Some(("docker", id.into())));
        assert_eq!(find(format!("0::/system.slice/docker-{id}.scope/init/x\n")), Some(("docker", id.into())));
        assert_eq!(find(format!("5:cpu:/docker/{id}\n0::/\n")), Some(("docker", id.into())));
        assert_eq!(find(format!("0::/user.slice/libpod-{id}.scope/container\n")), Some(("podman", id.into())));
        assert_eq!(find(format!("0::/kubepods.slice/pod1/cri-containerd-{id}.scope")), Some(("container", id.into())));
        assert_eq!(find("0::/lxc.payload.web/system.slice\n".into()), Some(("lxc", "web".into())));
        assert_eq!(find("0::/system.slice/docker.service\n".into()), None);
        assert_eq!(find("0::/user.slice/app-firefox-1234.scope\n".into()), None);
    }

    #[test]
    fn groups_add_up() {
        let p = |pid, cpu, container: Option<&str>| ProcessInfo {
            pid,
            name: "python3".into(),
            runtime: Some("python"),
            script: Some("a.py".into()),
            container: container.map(String::from),
            cpu,
            memory: 10,
            gpu: Some(cpu),
            ..Default::default()
        };
        let mut groups = group(&[p(1, 5.0, None), p(2, 7.0, None), p(3, 1.0, Some("python"))]);
        groups.sort_by_key(|g| g.count);
        assert_eq!(groups.len(), 2, "a container is not mixed up with a program of the same name");
        assert!(groups[0].container && groups[0].open);
        assert_eq!((groups[1].count, groups[1].cpu, groups[1].memory, groups[1].gpu), (2, 12.0, 20, Some(12.0)));
        assert_eq!(p(3, 1.0, Some("web")).label(), "a.py (python) in web");
    }
}
