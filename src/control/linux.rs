//! systemd, its journal, the settings of the kernel and the desktop, and the files in /etc.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use super::*;
use crate::util::exec;

const LIMIT: Duration = Duration::from_secs(20);
/// Some services take a minute and a half to stop.
const LONG: Duration = Duration::from_secs(200);
pub const STORES: [(&str, &str); 3] =
    [("kernel", "Kernel (sysctl)"), ("desktop", "Desktop (dconf)"), ("etc", "Files in /etc")];
const KEPT: &str = "/etc/sysctl.d/90-system-monitor.conf";
/// Accounts have their own programs, which keep the files together.
const NEVER: [&str; 6] = ["passwd", "shadow", "group", "gshadow", "subuid", "subgid"];

fn ask(program: &str, args: &[&str]) -> Result<String> {
    let done = exec(program, args, None, LIMIT)?;
    ensure!(done.success, "{program}: {}", done.stderr.trim());
    Ok(done.stdout)
}

// ---------------------------------------------------------------- the log

pub fn log(q: &Query) -> Result<Log> {
    let lines = q.lines.clamp(1, 5000).to_string();
    let mut args: Vec<String> = [
        "--no-pager",
        "-q",
        "-o",
        "json",
        "--output-fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,_COMM,_SYSTEMD_UNIT,_SYSTEMD_USER_UNIT,UNIT",
    ]
    .map(String::from)
    .to_vec();
    match q.source.as_str() {
        "kernel" => args.push("-k".into()),
        "own" => args.push("--user".into()),
        _ => {}
    }
    // The kernel's own list ends with the start, so -k and -b go together.
    args.push(format!("--boot=-{}", q.start).replace("-0", "0"));
    if let Some(l) = q.level {
        args.push(format!("--priority={}", l.min(7)));
    }
    if !q.unit.is_empty() {
        good_name(&q.unit)?;
        args.push(format!("--{}={}", if q.source == "own" { "user-unit" } else { "unit" }, q.unit));
    }
    if !q.text.is_empty() {
        args.extend([format!("--grep={}", literal(&q.text)), "--case-sensitive=false".into()]);
    }
    if q.after.is_empty() {
        args.push(format!("--lines={lines}"));
    } else {
        args.push(format!("--after-cursor={}", q.after));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = exec("journalctl", &args, None, LIMIT)?;
    // With --grep it ends with 1 if nothing fits.
    ensure!(done.success || done.stderr.trim().is_empty(), "journalctl: {}", done.stderr.trim());
    let (lines, last) = parse(&done.stdout);
    let all = exec("journalctl", &["-n", "0"], None, LIMIT).map(|d| d.stderr).unwrap_or_default();
    let note = all
        .contains("not seeing messages")
        .then(|| "Only your own messages are shown. Members of the group systemd-journal see all.".to_string());
    Ok(Log { lines, after: last.unwrap_or_else(|| q.after.clone()), note })
}

/// Search for exactly this text, not for a pattern.
fn literal(text: &str) -> String {
    text.chars()
        .flat_map(|c| (!c.is_alphanumeric() && c.is_ascii() && c != ' ').then_some('\\').into_iter().chain([c]))
        .collect()
}

fn parse(text: &str) -> (Vec<Line>, Option<String>) {
    let mut last = None;
    let one = |v: &Value| {
        let get = |k: &str| v[k].as_str().unwrap_or("").to_string();
        // What is no plain text comes as a list of bytes.
        let text = match &v["MESSAGE"] {
            Value::String(s) => s.clone(),
            Value::Array(a) => {
                String::from_utf8_lossy(&a.iter().filter_map(|b| b.as_u64().map(|b| b as u8)).collect::<Vec<_>>())
                    .into_owned()
            }
            _ => String::new(),
        };
        let either = |a: String, b: String| if a.is_empty() { b } else { a };
        Line {
            time: get("__REALTIME_TIMESTAMP").parse::<u64>().unwrap_or(0) / 1000,
            level: get("PRIORITY").parse().unwrap_or(6),
            from: either(get("SYSLOG_IDENTIFIER"), get("_COMM")),
            unit: either(either(get("UNIT"), get("_SYSTEMD_USER_UNIT")), get("_SYSTEMD_UNIT")),
            text,
        }
    };
    let lines = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .inspect(|v| last = v["__CURSOR"].as_str().map(String::from))
        .map(|v| one(&v))
        .collect();
    (lines, last)
}

// ---------------------------------------------------------------- services

fn scope(own: bool) -> &'static str {
    if own { "--user" } else { "--system" }
}

pub fn services(own: bool) -> Result<Vec<Service>> {
    const TYPES: &str = "--type=service,timer,socket,mount,path,target";
    let units = ask("systemctl", &[scope(own), "list-units", "--all", "--no-pager", "-o", "json", TYPES])?;
    let files = ask("systemctl", &[scope(own), "list-unit-files", "--no-pager", "-o", "json", TYPES])?;
    join(&units, &files)
}

fn join(units: &str, files: &str) -> Result<Vec<Service>> {
    let read = |t: &str| {
        serde_json::from_str::<Vec<Value>>(t).context("this version of systemd gives no list that can be read")
    };
    let get = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut start: HashMap<String, String> =
        read(files)?.iter().map(|v| (get(v, "unit_file"), get(v, "state"))).collect();
    let mut all: Vec<Service> = Vec::new();
    for v in read(units)? {
        let name = get(&v, "unit");
        // Units that others only mention.
        if get(&v, "load") == "not-found" {
            continue;
        }
        let from = start.remove(&name).unwrap_or_default();
        all.push(Service {
            about: get(&v, "description"),
            state: get(&v, "active"),
            detail: get(&v, "sub"),
            start: from,
            name,
        });
    }
    all.extend(start.into_iter().filter(|(n, _)| !n.contains("@.")).map(|(name, start)| Service {
        name,
        start,
        state: "inactive".into(),
        ..Service::default()
    }));
    all.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

/// What a stop would take along.
fn care(name: &str) -> Option<&'static str> {
    let is = |all: &[&str]| all.iter().any(|n| name.starts_with(n));
    if is(&[
        "dbus",
        "systemd-logind",
        "display-manager",
        "sddm",
        "gdm",
        "lightdm",
        "user@",
        "graphical.target",
        "multi-user.target",
        "default.target",
        "basic.target",
        "sysinit.target",
        "plasma-",
        "gnome-session",
    ]) {
        Some("Your desktop and everything open in it depends on it. Save your work first")
    } else if is(&["NetworkManager", "systemd-networkd", "systemd-resolved", "wpa_supplicant"]) {
        Some("The network depends on it. A connection from another PC breaks")
    } else if is(&["ssh"]) {
        Some("Nobody can sign in from another PC without it")
    } else if is(&["ufw", "firewalld", "nftables", "apparmor", "auditd"]) {
        Some("It protects this PC")
    } else if is(&["systemd-journald", "systemd-udevd", "polkit"]) {
        Some("Most other parts of the system need it")
    } else {
        None
    }
}

fn additions(own: bool, name: &str) -> Result<PathBuf> {
    let base = if own {
        dirs::config_dir().context("there is no folder for settings")?.join("systemd/user")
    } else {
        "/etc/systemd/system".into()
    };
    // The same file that “systemctl edit” makes.
    Ok(base.join(format!("{name}.d/override.conf")))
}

pub fn service(own: bool, name: &str) -> Result<About> {
    const ASKED: [(&str, &str); 14] = [
        ("Id", ""),
        ("Description", ""),
        ("ActiveState", ""),
        ("SubState", ""),
        ("UnitFileState", ""),
        ("LoadState", ""),
        ("MainPID", "Process"),
        ("MemoryCurrent", "Memory"),
        ("CPUUsageNSec", "Processor time"),
        ("NRestarts", "Restarts"),
        ("Result", "Last result"),
        ("ActiveEnterTimestamp", "Runs since"),
        ("FragmentPath", "File"),
        ("TriggeredBy", "Started by"),
    ];
    let names = ASKED.map(|(k, _)| k).join(",");
    let text = ask("systemctl", &[scope(own), "show", "--no-pager", "-p", &names, "--", name])?;
    let facts: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once('=')).collect();
    let get = |k: &str| facts.get(k).copied().unwrap_or("");
    ensure!(get("LoadState") != "not-found", "there is no service {name}");
    let shown = |(key, label): &(&str, &str)| {
        let v = get(key);
        if label.is_empty()
            || v.is_empty()
            || v == "[not set]"
            || v == "0" && *key != "NRestarts"
            || v == "18446744073709551615"
        {
            return None;
        }
        let number = v.parse::<f64>();
        let v = match (*key, number) {
            ("MemoryCurrent", Ok(n)) => crate::model::format_value(crate::model::Kind::Data, n),
            ("CPUUsageNSec", Ok(n)) => format!("{:.1} s", n / 1e9),
            _ => v.to_string(),
        };
        Some((label.to_string(), v))
    };
    Ok(About {
        service: Service {
            name: get("Id").into(),
            about: get("Description").into(),
            state: get("ActiveState").into(),
            detail: get("SubState").into(),
            start: get("UnitFileState").into(),
        },
        facts: ASKED.iter().filter_map(shown).collect(),
        text: exec("systemctl", &[scope(own), "cat", "--no-pager", "--", name], None, LIMIT)?.stdout,
        own: Some(fs::read_to_string(additions(own, name)?).unwrap_or_default()),
        care: care(name).map(String::from),
    })
}

// ---------------------------------------------------------------- settings

/// A place below a folder, without ways out of it.
fn below(base: &str, path: &str) -> Result<PathBuf> {
    ensure!(
        !path.split('/').any(|p| p == ".." || p == ".") && !path.contains(['\0', '\n']),
        "this is no place in {base}"
    );
    let at = Path::new(base).join(path.trim_matches('/'));
    let real = fs::canonicalize(&at).with_context(|| format!("there is no {}", at.display()))?;
    ensure!(real.starts_with(base), "{} leads out of {base}", at.display());
    Ok(real)
}

fn dconf_path(path: &str) -> Result<String> {
    ensure!(!path.contains("//") && !path.contains(char::is_control), "this is no place in the settings");
    let inner = path.trim_matches('/');
    Ok(if inner.is_empty() { "/".into() } else { format!("/{inner}/") })
}

pub fn tree(store: &str, path: &str) -> Result<Tree> {
    let mut t = Tree::default();
    match store {
        "kernel" => {
            for e in fs::read_dir(below("/proc/sys", path)?)?.flatten() {
                let (name, Ok(about)) = (e.file_name().to_string_lossy().into_owned(), e.metadata()) else { continue };
                if about.is_dir() {
                    t.folders.push(name);
                    continue;
                }
                let mode = about.permissions().mode();
                let read = if mode & 0o444 == 0 { None } else { fs::read_to_string(e.path()).ok() };
                let fixed = match &read {
                    None => Some("only the administrator can read it"),
                    Some(_) if mode & 0o222 == 0 => Some("the kernel only reports it"),
                    _ => None,
                };
                t.settings.push(Setting {
                    name,
                    kind: "text".into(),
                    value: read.unwrap_or_default().trim_end().into(),
                    fixed: fixed.map(String::from),
                });
            }
        }
        "desktop" => {
            let at = dconf_path(path)?;
            for l in ask("dconf", &["list", &at])?.lines() {
                match l.strip_suffix('/') {
                    Some(f) => t.folders.push(f.into()),
                    None => t.settings.push(Setting {
                        name: l.into(),
                        kind: "GVariant".into(),
                        value: ask("dconf", &["read", &format!("{at}{l}")])?.trim_end().into(),
                        fixed: None,
                    }),
                }
            }
        }
        "etc" => {
            for e in fs::read_dir(below("/etc", path)?).context("only the administrator can look into it")?.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let Ok(about) = fs::metadata(e.path()) else { continue };
                if about.is_dir() {
                    t.folders.push(name);
                } else if about.is_file() {
                    let whole = format!("{}/{name}", path.trim_matches('/'));
                    let fixed = file(&whole).err().map(|e| format!("{e:#}"));
                    t.settings.push(Setting { name, kind: "file".into(), value: String::new(), fixed });
                }
            }
        }
        _ => bail!("there are no such settings"),
    }
    t.folders.sort();
    t.settings.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(t)
}

/// A file in /etc that can be edited as text: its real place and what it holds.
fn file(path: &str) -> Result<(PathBuf, String)> {
    let at = below("/etc", path)?;
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    ensure!(
        !(at.parent() == Some(Path::new("/etc")) && NEVER.iter().any(|n| name.trim_end_matches('-') == *n)),
        "accounts are changed with usermod and passwd"
    );
    let about = fs::metadata(&at)?;
    ensure!(about.is_file() && about.len() < TEXT_LIMIT as u64, "it is no text of a usual size");
    let text = String::from_utf8(fs::read(&at).context("only the administrator can read it")?)
        .ok()
        .filter(|t| !t.contains('\0'))
        .context("it is no text")?;
    Ok((at, text))
}

pub fn read_file(path: &str) -> Result<String> {
    Ok(file(path)?.1)
}

/// A program that checks a file before it is used, if there is one for it. {} is the new text's place.
fn check(at: &Path, new: &Path) -> Result<()> {
    let new = new.to_string_lossy();
    let (program, args): (&str, Vec<&str>) = match at.to_string_lossy().as_ref() {
        "/etc/sudoers" => ("visudo", vec!["-c", "-f", &new]),
        p if p.starts_with("/etc/sudoers.d/") => ("visudo", vec!["-c", "-f", &new]),
        "/etc/fstab" => ("findmnt", vec!["--verify", "--tab-file", &new]),
        "/etc/ssh/sshd_config" => ("sshd", vec!["-t", "-f", &new]),
        _ => return Ok(()),
    };
    let done = exec(program, &args, None, LIMIT)?;
    ensure!(
        done.success,
        "{program} finds mistakes in it, so nothing was changed: {} {}",
        done.stdout.trim(),
        done.stderr.trim()
    );
    Ok(())
}

/// Change the lines that keep a kernel setting over a restart.
fn kept(old: &str, key: &str, value: Option<&str>) -> String {
    let own = |l: &&str| l.split('=').next().is_some_and(|k| k.trim() == key);
    let mut lines: Vec<String> = old.lines().filter(|l| !own(l)).map(String::from).collect();
    lines.extend(value.map(|v| format!("{key} = {v}")));
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// The name for sysctl.d. Slashes work there too, and dots in names of network cards stay right.
fn key(path: &str, name: &str) -> String {
    format!("{}/{name}", path.trim_matches('/')).trim_start_matches('/').to_string()
}

// ---------------------------------------------------------------- changes

pub fn plan(change: &Change) -> Result<Plan> {
    Ok(match change {
        Change::Service { own, name, act } => {
            good_name(name)?;
            let now = service(*own, name)?.service;
            let other = |act| Some(Change::Service { own: *own, name: name.clone(), act });
            let (text, undo) = match act {
                Act::Start => ("Start", (now.state != "active").then(|| other(Act::Stop)).flatten()),
                Act::Stop => ("Stop", (now.state == "active").then(|| other(Act::Start)).flatten()),
                Act::Restart => ("Restart", None),
                Act::Reload => ("Let read its settings again:", None),
                Act::Enable => {
                    ("Start by itself from now on:", (now.start == "disabled").then(|| other(Act::Disable)).flatten())
                }
                Act::Disable => {
                    ("Do not start by itself any more:", (now.start == "enabled").then(|| other(Act::Enable)).flatten())
                }
                Act::Mask => ("Forbid every start of", other(Act::Unmask)),
                Act::Unmask => ("Allow again to start", other(Act::Mask)),
            };
            let hurts = matches!(act, Act::Stop | Act::Restart | Act::Disable | Act::Mask);
            Plan {
                text: format!("{text} {name}"),
                administrator: !own,
                care: care(name).filter(|_| hurts).map(String::from),
                undo,
            }
        }
        Change::Additions { own, name, text, was } => {
            good_name(name)?;
            let now = fs::read_to_string(additions(*own, name)?).ok();
            ensure!(
                now.as_deref().unwrap_or("") == was.as_deref().unwrap_or(""),
                "the additions were changed in the meantime. Open them again"
            );
            ensure!(text.as_ref().is_none_or(|t| t.len() < TEXT_LIMIT && !t.contains('\0')), "this text is too large");
            let what = if text.is_some() { "Change" } else { "Remove" };
            let undo = Change::Additions { own: *own, name: name.clone(), text: now, was: text.clone() };
            Plan {
                text: format!("{what} the additions to {name}. They count from its next start"),
                administrator: !own,
                care: care(name).map(String::from),
                undo: Some(undo),
            }
        }
        Change::Set { store, path, name, kind, value, was } => {
            ensure!(!name.contains(['/', '\0', '\n']) && !name.is_empty(), "this is no name of a setting");
            let same = |now: &str| -> Result<()> {
                ensure!(
                    was.as_deref().is_none_or(|w| w == now),
                    "it was changed in the meantime, to {now}. Look at it again"
                );
                Ok(())
            };
            let back = |value: Option<String>| {
                Some(Change::Set {
                    store: store.clone(),
                    path: path.clone(),
                    name: name.clone(),
                    kind: kind.clone(),
                    value,
                    was: None,
                })
            };
            match store.as_str() {
                "kernel" => {
                    let at = below("/proc/sys", &key(path, name))?;
                    let now =
                        fs::read_to_string(at).context("only the administrator can read it")?.trim_end().to_string();
                    same(&now)?;
                    let value = value.as_ref().context("a setting of the kernel cannot be deleted")?;
                    ensure!(!value.contains(['\n', '\0']) && value.len() < 4096, "this value cannot be used");
                    let care = "A wrong value can make the PC slow or stop it. After a restart it counts again, until you take it back here";
                    Plan {
                        text: format!("Set {} to “{value}” (now “{now}”), also after a restart", key(path, name)),
                        administrator: true,
                        care: Some(care.into()),
                        undo: back(Some(now)),
                    }
                }
                "desktop" => {
                    let whole = format!("{}{name}", dconf_path(path)?);
                    let now = ask("dconf", &["read", &whole])?.trim_end().to_string();
                    same(&now)?;
                    let old = (!now.is_empty()).then_some(now);
                    let text = match value {
                        Some(v) => format!("Set {whole} to {v}"),
                        None => format!("Give {whole} its default back"),
                    };
                    Plan { text, administrator: false, care: None, undo: back(old) }
                }
                _ => bail!("there are no such settings"),
            }
        }
        Change::File { path, text, was } => {
            ensure!(text.len() < TEXT_LIMIT && !text.contains('\0'), "this text is too large");
            let (at, now) = file(path)?;
            ensure!(now == *was, "the file was changed in the meantime. Open it again");
            Plan {
                text: format!("Write {}", at.display()),
                administrator: true,
                care: Some("Programs can stop working if it has mistakes. A copy of the old file goes to /var/backups/system-monitor".into()),
                undo: Some(Change::File { path: path.clone(), text: now, was: text.clone() }),
            }
        }
        _ => bail!("there is no registry on Linux"),
    })
}

/// Write so that a power cut leaves the old text or the new one. A check can still refuse it.
fn put(at: &Path, text: &str, check: &dyn Fn(&Path) -> Result<()>) -> Result<()> {
    let name = at.file_name().context("no name")?.to_string_lossy();
    // A name that no program takes for one of its own files.
    let new = at.with_file_name(format!(".{name}.system-monitor~"));
    let write = || -> Result<()> {
        let mut f = fs::File::create(&new)?;
        match fs::metadata(at) {
            Ok(m) => {
                use std::os::unix::fs::MetadataExt;
                std::os::unix::fs::chown(&new, Some(m.uid()), Some(m.gid()))?;
                fs::set_permissions(&new, m.permissions())?;
            }
            Err(_) => fs::set_permissions(&new, fs::Permissions::from_mode(0o644))?,
        }
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        check(&new)?;
        fs::rename(&new, at)?;
        Ok(())
    };
    let ended = write();
    if ended.is_err() {
        let _ = fs::remove_file(&new);
    }
    ended
}

pub fn carry_out(change: &Change) -> Result<()> {
    // Seen as administrator again: names, places, and that nothing changed.
    plan(change)?;
    match change {
        Change::Service { own, name, act } => {
            let word = match act {
                Act::Start => "start",
                Act::Stop => "stop",
                Act::Restart => "restart",
                Act::Reload => "reload",
                Act::Enable => "enable",
                Act::Disable => "disable",
                Act::Mask => "mask",
                Act::Unmask => "unmask",
            };
            let done = exec("systemctl", &[scope(*own), "--no-ask-password", word, "--", name], None, LONG)?;
            ensure!(done.success, "{}", done.stderr.trim());
        }
        Change::Additions { own, name, text, .. } => {
            let at = additions(*own, name)?;
            let old = fs::read_to_string(&at).ok();
            let write = |text: Option<&str>| -> Result<()> {
                match text {
                    Some(t) => {
                        fs::create_dir_all(at.parent().context("no folder")?)?;
                        put(&at, t, &|_| Ok(()))?;
                    }
                    None if at.exists() => {
                        fs::remove_file(&at)?;
                        // Only goes if nothing else is in it.
                        let _ = fs::remove_dir(at.parent().context("no folder")?);
                    }
                    None => {}
                }
                ask("systemctl", &[scope(*own), "daemon-reload"]).map(|_| ())
            };
            write(text.as_deref())?;
            let state = ask("systemctl", &[scope(*own), "show", "-p", "LoadState,LoadError", "--", name])?;
            if state.contains("LoadState=bad-setting") || state.contains("LoadState=error") {
                write(old.as_deref())?;
                bail!(
                    "systemd refuses these additions, so the old ones are back: {}",
                    state.trim().replace('\n', ", ")
                );
            }
        }
        Change::Set { store, path, name, value, .. } if store == "kernel" => {
            let value = value.as_deref().context("no value")?;
            let at = below("/proc/sys", &key(path, name))?;
            fs::write(&at, value).with_context(|| format!("the kernel refuses “{value}”"))?;
            let old = fs::read_to_string(KEPT).unwrap_or_default();
            put(Path::new(KEPT), &kept(&old, &key(path, name), Some(value)), &|_| Ok(()))?;
        }
        Change::Set { path, name, value, .. } => {
            let whole = format!("{}{name}", dconf_path(path)?);
            match value {
                Some(v) => ask("dconf", &["write", &whole, v])?,
                None => ask("dconf", &["reset", &whole])?,
            };
        }
        Change::File { path, text, .. } => {
            let (at, _) = file(path)?;
            let time = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
            let copy = PathBuf::from(format!("/var/backups/system-monitor/{time}"));
            fs::create_dir_all(&copy)?;
            fs::set_permissions(&copy, fs::Permissions::from_mode(0o700))?;
            fs::copy(&at, copy.join(at.file_name().context("no name")?))?;
            put(&at, text, &|new| check(&at, new))?;
        }
        _ => bail!("there is no registry on Linux"),
    }
    Ok(())
}

pub fn as_administrator(change: &Change) -> Result<()> {
    crate::disks::parts::helped(
        &["control"],
        &(serde_json::to_string(change)? + "\n"),
        &AtomicBool::new(false),
        &mut |l| {
            let v: Value = serde_json::from_str(l).context("the helper gave an unexpected answer")?;
            v["error"].as_str().map_or(Ok(()), |e| Err(anyhow::anyhow!("{e}")))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_journal_is_read() {
        let (lines, last) = parse(
            "{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"1798568125585967\",\"PRIORITY\":\"4\",\"SYSLOG_IDENTIFIER\":\"kernel\",\"MESSAGE\":\"hot\"}\nnoise\n{\"__CURSOR\":\"b\",\"MESSAGE\":[104,105],\"_COMM\":\"x\",\"_SYSTEMD_UNIT\":\"init.scope\",\"UNIT\":\"ssh.service\"}\n",
        );
        assert_eq!((lines.len(), last.as_deref()), (2, Some("b")));
        assert_eq!(
            lines[0],
            Line { time: 1_798_568_125_585, level: 4, from: "kernel".into(), text: "hot".into(), ..Line::default() }
        );
        assert_eq!(
            (lines[1].text.as_str(), lines[1].from.as_str(), lines[1].unit.as_str()),
            ("hi", "x", "ssh.service")
        );
        assert_eq!(literal("a.b (c) é"), "a\\.b \\(c\\) é");
    }

    #[test]
    fn running_and_sleeping_services_become_one_list() {
        let units = r#"[{"unit":"b.service","load":"loaded","active":"active","sub":"running","description":"B"},{"unit":"gone.service","load":"not-found","active":"inactive","sub":"dead","description":"gone"}]"#;
        let files = r#"[{"unit_file":"b.service","state":"enabled"},{"unit_file":"a.service","state":"disabled"},{"unit_file":"t@.service","state":"static"}]"#;
        let all = join(units, files).unwrap();
        assert_eq!(
            all.iter().map(|s| (s.name.as_str(), s.state.as_str(), s.start.as_str())).collect::<Vec<_>>(),
            [("a.service", "inactive", "disabled"), ("b.service", "active", "enabled")]
        );
    }

    #[test]
    fn nothing_leads_out_of_its_folder() {
        assert!(below("/proc/sys", "vm").is_ok());
        for bad in ["../etc", "vm/../../version", "no-such-thing"] {
            assert!(below("/proc/sys", bad).is_err(), "{bad}");
        }
        assert!(file("shadow").is_err() && file("passwd").is_err() && file("passwd-").is_err());
        // It points to a file in /run or /usr on most systems.
        if fs::canonicalize("/etc/os-release").is_ok_and(|p| !p.starts_with("/etc")) {
            assert!(file("os-release").unwrap_err().to_string().contains("leads out"));
        }
    }

    #[test]
    fn kernel_settings_are_kept_once() {
        let one = kept("# mine\nvm/swappiness = 60\n", "vm/swappiness", Some("10"));
        assert_eq!(one, "# mine\nvm/swappiness = 10\n");
        assert_eq!(kept(&one, "vm/swappiness", None), "# mine\n");
        assert_eq!(key("/net/ipv4/", "ip_forward"), "net/ipv4/ip_forward");
        let set = |value: Option<&str>, was: Option<&str>| Change::Set {
            store: "kernel".into(),
            path: "vm".into(),
            name: "swappiness".into(),
            kind: "text".into(),
            value: value.map(Into::into),
            was: was.map(Into::into),
        };
        let p = plan(&set(Some("10"), None)).unwrap();
        assert!(p.administrator && matches!(p.undo, Some(Change::Set { value: Some(_), .. })));
        assert!(plan(&set(None, None)).is_err());
        assert!(plan(&set(Some("1\nkernel.x = 2"), None)).is_err());
        assert!(plan(&set(Some("10"), Some("no number"))).unwrap_err().to_string().contains("meantime"));
    }

    #[test]
    fn files_are_replaced_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("system-monitor-put-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let at = dir.join("x.conf");
        fs::write(&at, "old").unwrap();
        fs::set_permissions(&at, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(
            put(&at, "bad", &|new| {
                assert_eq!(fs::read_to_string(new)?, "bad");
                bail!("no")
            })
            .is_err()
        );
        assert_eq!(fs::read_to_string(&at).unwrap(), "old");
        put(&at, "new", &|_| Ok(())).unwrap();
        assert_eq!(
            (fs::read_to_string(&at).unwrap().as_str(), fs::metadata(&at).unwrap().permissions().mode() & 0o777),
            ("new", 0o640)
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
