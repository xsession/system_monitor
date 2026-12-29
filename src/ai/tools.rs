//! What a language model can do here: look at the PC, run a test, add an
//! alert. The assistant and the MCP server offer the same tools.
//!
//! They are made for small models: short answers with units, and errors that
//! say what to do. No tool runs a command or reads a file of the user's.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use chrono::{Local, TimeZone};
use serde_json::{Map, Value, json};

use crate::alerts::{Op, Rule};
use crate::drivers::{self, Fix, Status};
use crate::export::{self, Format};
use crate::hub::{Hub, SensorView, lock};
use crate::model::{Category, Kind, format_value};
use crate::network::{Medium, Scope};
use crate::stress::{self, Runner, Test};
use crate::util::{glob, now_ms};

/// A test started by a model ends after this many seconds at the latest.
const LONGEST_TEST: u64 = 600;

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// Changes something or loads the hardware, so the user is asked first.
    pub changes: bool,
    /// The arguments it takes, as JSON schema properties.
    arguments: fn() -> Value,
    required: &'static [&'static str],
}

impl Tool {
    pub fn schema(&self) -> Value {
        json!({ "type": "object", "properties": (self.arguments)(), "required": self.required, "additionalProperties": false })
    }
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "skill",
        title: "Read a skill",
        description: "Short recipes for common tasks. Without a name: lists them. Read the fitting one before you start.",
        changes: false,
        arguments: || json!({ "name": { "type": "string", "description": "Such as pc-is-slow" } }),
        required: &[],
    },
    Tool {
        name: "overview",
        title: "Look at the PC",
        description: "The state of the PC now: load, temperatures, memory, busiest programs, active alerts, security findings, running test. A good first call.",
        changes: false,
        arguments: || json!({}),
        required: &[],
    },
    Tool {
        name: "sensors",
        title: "Read sensors",
        description: "Sensors with their id, value now, lowest, highest and average since the monitor started, and the limit the hardware declares.",
        changes: false,
        arguments: || {
            json!({
                "search": { "type": "string", "description": "Words in the id, device or name, such as \"gpu fan\". An id with * also works" },
                "category": { "type": "string", "enum": ["cpu", "gpu", "memory", "storage", "network", "battery", "board"] },
                "kind": { "type": "string", "enum": ["temperature", "voltage", "current", "power", "energy", "fan", "clock", "load", "level", "data", "throughput", "duration", "count"] },
            })
        },
        required: &[],
    },
    Tool {
        name: "history",
        title: "Read the history",
        description: "How sensors changed: extremes with their time, about 20 points, and which programs were busy at the peak of the first sensor. Goes back weeks if the monitor ran.",
        changes: false,
        arguments: || {
            json!({
                "sensors": { "type": "array", "items": { "type": "string" }, "description": "One to six sensor ids from `sensors`" },
                "minutes": { "type": "integer", "description": "How far back, 60 if absent. A week is 10080" },
            })
        },
        required: &["sensors"],
    },
    Tool {
        name: "programs",
        title: "Look at the programs",
        description: "The busiest programs, containers and scripts with processor, memory, disk and GPU use: now, or some minutes ago.",
        changes: false,
        arguments: || json!({ "minutes_ago": { "type": "integer", "description": "0 or absent means now" } }),
        required: &[],
    },
    Tool {
        name: "hardware",
        title: "Read the hardware list",
        description: "What the PC is made of: processor, board, memory modules, graphics cards, drives, system.",
        changes: false,
        arguments: || json!({}),
        required: &[],
    },
    Tool {
        name: "drivers",
        title: "Check the drivers",
        description: "Driver problems with their fixes. With `search`: the matching devices with driver and version, also those without a problem.",
        changes: false,
        arguments: || {
            json!({
                "search": { "type": "string", "description": "Part of a device or driver name, such as wifi or nvidia" },
                "scan_again": { "type": "boolean", "description": "Scan now instead of using the last scan" },
            })
        },
        required: &[],
    },
    Tool {
        name: "health",
        title: "Check the health",
        description: "Condition of the drives, what slows the PC down and why, failed services, and crashes and other incidents of the last 30 days.",
        changes: false,
        arguments: || json!({}),
        required: &[],
    },
    Tool {
        name: "disk_space",
        title: "Look at the disk space",
        description: "How full the drives are and how fast they fill up. With `folder`: what takes the space in it, and which folders grew since an earlier scan. Folders and sizes only, never contents.",
        changes: false,
        arguments: || {
            json!({
                "folder": { "type": "string", "description": "A full path, such as /home. Ask again with a folder from the answer to look deeper" },
                "scan_again": { "type": "boolean", "description": "Measure the folder now. It can take minutes; without it, the last scan is used" },
            })
        },
        required: &[],
    },
    Tool {
        name: "network",
        title: "Look at the network",
        description: "Which programs use the network, their connections and speed, and which ports are open to other devices.",
        changes: false,
        arguments: || {
            json!({
                "through": { "type": "string", "description": "\"vpn\", \"not-vpn\", or the name of one network such as wg0. Absent means all" },
                "program": { "type": "string", "description": "Only this program" },
            })
        },
        required: &[],
    },
    Tool {
        name: "security",
        title: "Read the security findings",
        description: "Signs of weak spots, malware and break-ins that the live checks found, with what to do.",
        changes: false,
        arguments: || json!({}),
        required: &[],
    },
    Tool {
        name: "alerts",
        title: "Read the alerts",
        description: "The alert rules, the alerts active now, and the latest events.",
        changes: false,
        arguments: || json!({}),
        required: &[],
    },
    Tool {
        name: "alert_add",
        title: "Add an alert rule",
        description: "Adds a rule that warns when a sensor goes above or below a value.",
        changes: true,
        arguments: || {
            json!({
                "name": { "type": "string", "description": "What the warning says, such as \"GPU is hot\"" },
                "sensor": { "type": "string", "description": "A sensor id from `sensors`" },
                "when": { "type": "string", "enum": ["above", "below"] },
                "value": { "type": "number", "description": "In the sensor's unit. Data is in bytes" },
                "for_seconds": { "type": "integer", "description": "How long it must last, 10 if absent" },
            })
        },
        required: &["name", "sensor", "when", "value"],
    },
    Tool {
        name: "alert_remove",
        title: "Remove an alert rule",
        description: "Removes the alert rule with this name.",
        changes: true,
        arguments: || json!({ "name": { "type": "string" } }),
        required: &["name"],
    },
    Tool {
        name: "test_start",
        title: "Start a test",
        description: "Starts one stability test or benchmark. It loads the hardware fully, so the PC gets hot, loud and slow. Then call test_status.",
        changes: true,
        arguments: || {
            json!({
                "test": { "type": "string", "enum": ["cpu", "linpack", "memory", "gpu", "vram", "power", "storage", "latency"], "description": "power: processor and graphics card together. latency: speed of caches and memory" },
                "seconds": { "type": "integer", "description": "3 to 600; 60 if absent" },
                "threads": { "type": "integer", "description": "All if absent" },
                "gpu": { "type": "integer", "description": "Number of the graphics card, 0 if absent" },
            })
        },
        required: &["test"],
    },
    Tool {
        name: "test_status",
        title: "Look at the test",
        description: "How the running test is going, or the result of the last one.",
        changes: false,
        arguments: || json!({ "wait_seconds": { "type": "integer", "description": "Wait up to this long, at most 60, for it to end" } }),
        required: &[],
    },
    Tool {
        name: "test_stop",
        title: "Stop the test",
        description: "Stops the running test.",
        changes: false,
        arguments: || json!({}),
        required: &[],
    },
    Tool {
        name: "reports",
        title: "Read saved test results",
        description: "Saved results, the newest first. With `ids`: a table that compares them.",
        changes: false,
        arguments: || json!({ "ids": { "type": "array", "items": { "type": "string" } } }),
        required: &[],
    },
    Tool {
        name: "docs",
        title: "Look into the documentation",
        description: "This program's documentation: `search` finds sections, `page` gives a whole page.",
        changes: false,
        arguments: || json!({ "search": { "type": "string" }, "page": { "type": "string", "description": "Such as alerts" } }),
        required: &[],
    },
];

/// Skills by name, as they are in the `skills` folder.
pub const SKILLS: &[(&str, &str)] = &[
    ("pc-checkup", include_str!("../../skills/pc-checkup/SKILL.md")),
    ("pc-is-slow", include_str!("../../skills/pc-is-slow/SKILL.md")),
    ("pc-is-hot", include_str!("../../skills/pc-is-hot/SKILL.md")),
    ("pc-crashes", include_str!("../../skills/pc-crashes/SKILL.md")),
    ("pc-drivers", include_str!("../../skills/pc-drivers/SKILL.md")),
    ("pc-security", include_str!("../../skills/pc-security/SKILL.md")),
    ("pc-benchmark", include_str!("../../skills/pc-benchmark/SKILL.md")),
    ("pc-alerts", include_str!("../../skills/pc-alerts/SKILL.md")),
];

const DOCS: &[(&str, &str)] = &[
    ("sensors", include_str!("../../docs/sensors.md")),
    ("graphs", include_str!("../../docs/graphs.md")),
    ("alerts", include_str!("../../docs/alerts.md")),
    ("network", include_str!("../../docs/network.md")),
    ("health", include_str!("../../docs/health.md")),
    ("disks", include_str!("../../docs/disks.md")),
    ("drivers", include_str!("../../docs/drivers.md")),
    ("benchmarks", include_str!("../../docs/benchmarks.md")),
    ("assistant", include_str!("../../docs/assistant.md")),
    ("settings", include_str!("../../docs/settings.md")),
    ("api", include_str!("../../docs/api.md")),
    ("install", include_str!("../../docs/install.md")),
];

/// The `description` line of a skill's header.
pub fn about(skill: &str) -> &str {
    skill.lines().find_map(|l| l.strip_prefix("description: ")).unwrap_or("")
}

/// A skill without its header.
pub fn body(skill: &str) -> &str {
    skill.strip_prefix("---").and_then(|s| s.split_once("\n---")).map_or(skill, |(_, b)| b.trim())
}

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

/// The sensors nearest to a wrong id: those that share the most words, also in their description.
fn nearest(wrong: &str, sensors: &[SensorView]) -> String {
    let wrong = wrong.to_lowercase();
    let words: Vec<&str> = wrong.split(|c: char| !c.is_alphanumeric()).filter(|p| p.len() > 1).collect();
    let rate = |s: &SensorView| {
        let all = format!("{} {} {} {} {}", s.id, s.device, s.name, json!(s.category), json!(s.kind)).to_lowercase();
        words.iter().filter(|w| all.contains(**w)).count()
    };
    let mut rated: Vec<(usize, &str)> =
        sensors.iter().map(|s| (rate(s), s.id.as_str())).filter(|(rating, _)| *rating > 0).collect();
    rated.sort_by_key(|(rating, _)| std::cmp::Reverse(*rating));
    rated.into_iter().take(5).map(|(_, id)| id).collect::<Vec<_>>().join(", ")
}

pub(crate) fn clock(ms: u64) -> String {
    let time = Local.timestamp_millis_opt(ms as i64).single();
    time.map_or_else(String::new, |t| t.format("%Y-%m-%d %H:%M:%S").to_string())
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Small models like to put numbers in quotes.
fn number(args: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    let n = match args.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim().parse().ok(),
        Some(v) => v.as_f64(),
    };
    match n.filter(|n: &f64| n.is_finite()) {
        Some(n) => Ok(Some(n)),
        None => bail!("{key} must be a number"),
    }
}

fn whole(args: &Map<String, Value>, key: &str) -> Result<Option<u64>> {
    let n = number(args, key)?;
    ensure!(n.is_none_or(|n| n >= 0.0), "{key} must not be negative");
    Ok(n.map(|n| n as u64))
}

fn list(args: &Map<String, Value>, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        Some(Value::String(s)) => match serde_json::from_str(s) {
            Ok(list) => list,
            Err(_) => s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        },
        _ => Vec::new(),
    }
}

fn fixes(list: &[Fix]) -> Vec<String> {
    list.iter().map(|f| f.command.as_ref().map_or(f.text.clone(), |c| format!("{} Command: {c}", f.text))).collect()
}

fn finding(f: &drivers::Finding) -> Value {
    json!({ "status": f.status, "title": f.title, "detail": f.detail, "what_to_do": fixes(&f.fixes) })
}

fn sensor(s: &SensorView) -> Value {
    let show = |v: f64| format_value(s.kind, v);
    let mut out = json!({
        "id": s.id, "name": format!("{} · {}", s.device, s.name), "now": s.value.map(show),
        "lowest": show(s.min), "highest": show(s.max), "average": show(s.avg),
    });
    if let Some(l) = s.limit {
        out["limit"] = json!(show(l));
    }
    out
}

/// What the tools work on.
pub struct Bench {
    pub hub: Arc<Hub>,
    pub runner: Arc<Runner>,
    /// The latest driver scan.
    pub drivers: Mutex<Option<Arc<drivers::Report>>>,
    pub hardware: Mutex<Option<Value>>,
}

impl Bench {
    pub fn new(hub: Arc<Hub>, runner: Arc<Runner>) -> Self {
        Self { hub, runner, drivers: Mutex::default(), hardware: Mutex::default() }
    }

    /// The hardware list. It is kept, because Windows takes seconds to make it.
    pub fn hardware(&self, again: bool) -> Value {
        let known = lock(&self.hardware).clone();
        if let Some(list) = known.filter(|_| !again) {
            return list;
        }
        let list = json!(crate::inventory::collect());
        *lock(&self.hardware) = Some(list.clone());
        list
    }

    pub fn scan(&self, again: bool) -> Arc<drivers::Report> {
        let known = lock(&self.drivers).clone();
        if let Some(r) = known.filter(|_| !again) {
            return r;
        }
        let report = Arc::new(drivers::scan());
        *lock(&self.drivers) = Some(report.clone());
        report
    }

    /// Run a tool. `stopped` ends a wait early.
    pub fn call(&self, name: &str, args: &Value, stopped: &dyn Fn() -> bool) -> Result<Value> {
        let Some(tool) = find(name) else {
            let names: Vec<_> = TOOLS.iter().map(|t| t.name).collect();
            bail!("there is no tool {name}. The tools are: {}", names.join(", "));
        };
        let none = Map::new();
        let args = match args {
            Value::Null => &none,
            Value::Object(o) => o,
            _ => bail!("the arguments must be a JSON object"),
        };
        let known = (tool.arguments)();
        let known = known.as_object().unwrap_or(&none);
        if let Some(wrong) = args.keys().find(|k| !known.contains_key(*k)) {
            let names: Vec<_> = known.keys().cloned().collect();
            let names = if names.is_empty() { "none".into() } else { names.join(", ") };
            bail!("{name} has no argument {wrong}. It takes: {names}");
        }
        if let Some(missing) = tool.required.iter().find(|r| args.get(**r).is_none_or(Value::is_null)) {
            bail!("{name} needs the argument {missing}");
        }
        for (key, value) in args {
            let allowed = known[key]["enum"].as_array();
            if let Some(allowed) = allowed.filter(|a| !value.is_null() && !a.contains(value)) {
                let allowed: Vec<_> = allowed.iter().filter_map(Value::as_str).collect();
                bail!("{key} must be one of: {}", allowed.join(", "));
            }
        }
        match name {
            "skill" => skill(text(args, "name")),
            "overview" => Ok(self.overview()),
            "sensors" => self.sensors(args),
            "history" => self.history(args),
            "programs" => self.programs(whole(args, "minutes_ago")?.unwrap_or(0)),
            "hardware" => Ok(self.hardware(false)),
            "drivers" => Ok(self.driver_report(text(args, "search"), args.get("scan_again") == Some(&json!(true)))),
            "health" => Ok(self.health()),
            "disk_space" => self.disk_space(text(args, "folder"), args.get("scan_again") == Some(&json!(true))),
            "network" => self.network(text(args, "through"), text(args, "program")),
            "security" => self.security(),
            "alerts" => Ok(self.alerts()),
            "alert_add" => self.alert_add(args),
            "alert_remove" => self.alert_remove(text(args, "name").unwrap_or("")),
            "test_start" => self.test_start(args),
            "test_status" => Ok(self.test_status(whole(args, "wait_seconds")?.unwrap_or(0).min(60), stopped)),
            "test_stop" => {
                let was = self.runner.progress().is_some();
                self.runner.cancel();
                Ok(json!({ "stopped": was }))
            }
            "reports" => self.reports(&list(args, "ids")),
            "docs" => docs(text(args, "search"), text(args, "page")),
            _ => bail!("the tool {name} does nothing"),
        }
    }

    pub fn overview(&self) -> Value {
        let s = self.hub.snapshot();
        let own: Vec<&SensorView> =
            s.sensors.iter().filter(|x| x.value.is_some() && !x.hidden && !x.id.starts_with("remote/")).collect();
        let highest = |pick: &dyn Fn(&SensorView) -> bool| {
            own.iter()
                .filter(|x| pick(x))
                .max_by(|a, b| a.value.partial_cmp(&b.value).unwrap_or(std::cmp::Ordering::Equal))
        };
        let mut main: Vec<&SensorView> = Vec::new();
        for id in ["cpu/load", "cpu/clock", "memory/used-percent", "battery/0/charge"] {
            main.extend(own.iter().filter(|x| x.id == id));
        }
        for category in [Category::Cpu, Category::Gpu, Category::Storage, Category::Board] {
            main.extend(highest(&|x| x.category == category && x.kind == Kind::Temperature));
        }
        main.extend(own.iter().filter(|x| x.category == Category::Gpu && matches!(x.kind, Kind::Load | Kind::Power)));
        main.extend(highest(&|x| x.id.ends_with("/busy")));
        for end in ["/down", "/up"] {
            main.extend(highest(&|x| x.id.starts_with("net/") && x.id.ends_with(end)));
        }
        let brief = |x: &&SensorView| {
            let limit = x.limit.map(|l| format!(" (limit {})", format_value(x.kind, l))).unwrap_or_default();
            json!({ "id": x.id, "name": format!("{} · {}", x.device, x.name), "now": format!("{}{limit}", format_value(x.kind, x.value.unwrap_or(0.0))) })
        };
        let open = self.hub.watcher().map(|w| {
            let view = w.view();
            let open = view.findings.iter().filter(|f| f.ended.is_none() && !f.expected && f.status <= Status::Warning);
            open.map(|f| f.title.clone()).collect::<Vec<_>>()
        });
        json!({
            "time": clock(now_ms()),
            "system": std::env::consts::OS,
            "main_sensors": main.iter().take(20).map(brief).collect::<Vec<_>>(),
            "busiest_programs": s.groups.iter().take(5).map(|g| format!("{}: {:.1} % CPU, {}", g.name, g.cpu, format_value(Kind::Data, g.memory as f64))).collect::<Vec<_>>(),
            "active_alerts": s.alerts.iter().map(|a| format!("{}: {}", a.rule, a.describe())).collect::<Vec<_>>(),
            "security_findings": open,
            "running_test": self.runner.progress().map(|p| p.name),
            "notes": s.notes,
        })
    }

    fn sensors(&self, args: &Map<String, Value>) -> Result<Value> {
        let s = self.hub.snapshot();
        let search = text(args, "search").unwrap_or("").to_lowercase();
        let same = |key: &str, v: Value| text(args, key).is_none_or(|t| v == json!(t));
        let mut rest: Vec<&SensorView> =
            s.sensors.iter().filter(|x| same("category", json!(x.category)) && same("kind", json!(x.kind))).collect();
        if search.contains('*') {
            rest.retain(|x| glob(&search, &x.id));
        } else if !search.is_empty() {
            let all = |x: &SensorView| format!("{} {} {}", x.id, x.device, x.name).to_lowercase();
            rest.retain(|x| search.split_whitespace().all(|w| all(x).contains(w)));
        }
        if rest.is_empty() {
            let near = nearest(&search, &s.sensors);
            let near = if near.is_empty() { near } else { format!(" Did you mean: {near}?") };
            bail!("no sensor fits.{near} Without arguments, `sensors` lists what there is");
        }
        const MOST: usize = 40;
        if args.is_empty() && rest.len() > MOST {
            let mut devices: BTreeMap<(String, &str), usize> = BTreeMap::new();
            for x in &rest {
                let category = json!(x.category).as_str().unwrap_or("").to_string();
                *devices.entry((category, &x.device)).or_default() += 1;
            }
            let devices: Vec<_> = devices
                .into_iter()
                .map(|((category, device), n)| json!({ "category": category, "device": device, "sensors": n }))
                .collect();
            return Ok(json!({ "devices": devices, "next": "call sensors again with search, category or kind" }));
        }
        let shown: Vec<_> = rest.iter().take(MOST).map(|x| sensor(x)).collect();
        let mut out = json!({ "sensors": shown });
        if rest.len() > MOST {
            out["more"] = json!(format!("{} more: search for less", rest.len() - MOST));
        }
        Ok(out)
    }

    fn known_sensor(&self, id: &str) -> Result<SensorView> {
        let s = self.hub.snapshot().sensors;
        if let Some(found) = s.iter().find(|x| x.id == id) {
            return Ok(found.clone());
        }
        let near = nearest(id, &s);
        let near = if near.is_empty() { "find it with `sensors`".into() } else { format!("did you mean: {near}?") };
        bail!("there is no sensor {id}; {near}")
    }

    fn history(&self, args: &Map<String, Value>) -> Result<Value> {
        let ids = list(args, "sensors");
        ensure!((1..=6).contains(&ids.len()), "give one to six sensor ids");
        let minutes = whole(args, "minutes")?.unwrap_or(60).clamp(1, 3650 * 1440);
        let known = ids.iter().map(|id| self.known_sensor(id)).collect::<Result<Vec<_>>>()?;
        let h = self.hub.record_of(&ids, minutes * 60, Some(600));
        ensure!(!h.times.is_empty(), "nothing is recorded for that time");
        let mut peak = None;
        let mut out = Vec::new();
        for s in &known {
            let Some(series) = h.series.get(&s.id) else { continue };
            let show = |v: f32| format_value(s.kind, v.into());
            let extreme = |from: Option<&Vec<Option<f32>>>, better: fn(f32, f32) -> bool| {
                let values = from.unwrap_or(series).iter().zip(&h.times).filter_map(|(v, t)| v.map(|v| (v, *t)));
                values.reduce(|a, b| if better(b.0, a.0) { b } else { a })
            };
            let (low, high) = (extreme(h.low.get(&s.id), |a, b| a < b), extreme(h.high.get(&s.id), |a, b| a > b));
            let (Some(low), Some(high)) = (low, high) else {
                out.push(json!({ "id": s.id, "note": "nothing recorded in that time" }));
                continue;
            };
            peak = peak.or(Some(high.1));
            let step = series.len().div_ceil(20);
            let points: Vec<_> = series
                .chunks(step)
                .zip(h.times.chunks(step))
                .filter_map(|(v, t)| {
                    let real: Vec<f32> = v.iter().flatten().copied().collect();
                    let mean = real.iter().sum::<f32>() / real.len() as f32;
                    (!real.is_empty()).then(|| format!("{}: {}", clock(t[0]), show(mean)))
                })
                .collect();
            out.push(json!({
                "id": s.id, "name": format!("{} · {}", s.device, s.name),
                "lowest": format!("{} at {}", show(low.0), clock(low.1)),
                "highest": format!("{} at {}", show(high.0), clock(high.1)),
                "averages": points,
            }));
        }
        let busy = peak.and_then(|t| self.hub.programs(t)).map(|p| self.at_that_time(&p));
        Ok(json!({ "from": clock(h.times[0]), "sensors": out, "programs_at_the_highest_of_the_first": busy }))
    }

    fn at_that_time(&self, p: &crate::archive::Programs) -> Value {
        let line = |p: &crate::archive::Program| {
            let gpu = p.gpu.map(|g| format!(", {g:.0} % GPU")).unwrap_or_default();
            format!("{}: {:.1} % CPU, {}{gpu}", p.name, p.cpu, format_value(Kind::Data, p.memory as f64))
        };
        json!({ "time": clock(p.time), "programs": p.programs.iter().map(line).collect::<Vec<_>>() })
    }

    fn programs(&self, minutes_ago: u64) -> Result<Value> {
        if minutes_ago > 0 {
            let time = now_ms().saturating_sub(minutes_ago * 60_000);
            return match self.hub.programs(time) {
                Some(p) => Ok(self.at_that_time(&p)),
                None => bail!("no programs were recorded for {}", clock(time)),
            };
        }
        let s = self.hub.snapshot();
        let bytes = |b: u64| format_value(Kind::Data, b as f64);
        let groups: Vec<_> = s
            .groups
            .iter()
            .take(15)
            .map(|g| {
                let inside: Vec<_> = s
                    .processes
                    .iter()
                    .filter(|p| p.group() == g.name)
                    .take(6)
                    .map(|p| format!("{} (process {}): {:.1} % CPU, {}", p.label(), p.pid, p.cpu, bytes(p.memory)))
                    .collect();
                let mut out = json!({ "name": g.name, "processes": g.count, "cpu": format!("{:.1} %", g.cpu), "memory": bytes(g.memory) });
                if g.container {
                    out["container"] = json!(true);
                }
                if let Some(d) = g.disk {
                    out["disk"] = json!(format_value(Kind::Throughput, d));
                }
                if let Some(p) = g.gpu {
                    out["gpu"] = json!(format!("{p:.0} %"));
                }
                if g.open || g.count > 1 {
                    out["inside"] = json!(inside);
                }
                out
            })
            .collect();
        Ok(json!({ "cpu_means": "percent of the whole processor", "programs": groups }))
    }

    fn driver_report(&self, search: Option<&str>, again: bool) -> Value {
        let r = self.scan(again);
        let fits = |d: &drivers::Device| match search {
            Some(s) => {
                let all = format!("{} {} {}", d.name, d.class, d.driver.as_deref().unwrap_or("")).to_lowercase();
                s.to_lowercase().split_whitespace().all(|w| all.contains(w))
            }
            None => d.status <= Status::Warning,
        };
        let devices: Vec<_> = r
            .devices
            .iter()
            .filter(|d| fits(d))
            .take(25)
            .map(|d| json!({ "name": d.name, "class": d.class, "driver": d.driver, "version": d.version, "status": d.status, "problems": d.problems, "what_to_do": fixes(&d.fixes) }))
            .collect();
        json!({
            "scanned": clock(r.time), "system": r.system, "devices_checked": r.devices.len(),
            "findings": r.findings.iter().map(finding).collect::<Vec<_>>(),
            (if search.is_some() { "devices" } else { "devices_with_problems" }): devices,
            "notes": r.notes,
        })
    }

    fn health(&self) -> Value {
        let h = crate::health::check(&self.hub);
        let all = |l: &[drivers::Finding]| l.iter().map(finding).collect::<Vec<_>>();
        let incidents: Vec<_> = h
            .incidents
            .iter()
            .filter(|i| i.status <= Status::Warning)
            .take(15)
            .map(|i| json!({ "time": clock(i.time), "title": i.title, "detail": i.detail, "times": i.count }))
            .collect();
        let quiet = h.incidents.len() - h.incidents.iter().filter(|i| i.status <= Status::Warning).count();
        json!({
            "drives": all(&h.drives), "slowdowns": all(&h.slowdowns), "setup": all(&h.setup), "services": all(&h.services),
            "incidents": incidents, "harmless_incidents_left_out": quiet, "notes": h.notes,
        })
    }

    fn disk_space(&self, folder: Option<&str>, again: bool) -> Result<Value> {
        let disks = &self.hub.disks;
        let Some(folder) = folder else {
            ensure!(!again, "say which folder to scan, such as the `mount` of a drive");
            let size = |v: u64| format_value(Kind::Data, v as f64);
            let volumes: Vec<_> = crate::disks::volumes(self.hub.archive())
                .iter()
                .map(|v| {
                    let pace = v.growth.map(|(a_day, days)| {
                        let sign = if a_day < 0.0 { "-" } else { "+" };
                        format!("{sign}{} a day over the last {days:.0} days", size(a_day.abs() as u64))
                    });
                    json!({ "mount": v.mount, "size": size(v.total), "free": size(v.free), "growth": pace, "full_in_days": v.days_left.map(f64::round) })
                })
                .collect();
            let mut out = disks.describe(None)?;
            out["drives"] = json!(volumes);
            return Ok(out);
        };
        let folder = std::path::Path::new(folder);
        ensure!(folder.is_absolute(), "give the full path of the folder, such as /home or C:\\Users");
        if again {
            disks.start(folder)?;
        }
        // Small folders are done at once. For a large one the model asks again.
        for _ in 0..80 {
            if disks.running().is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if let Some(p) = disks.running() {
            let seen = p.seen();
            return Ok(
                json!({ "scanning": seen.root, "files_so_far": seen.files, "next": "call disk_space again without scan_again, in a while" }),
            );
        }
        disks.describe(Some(folder))
    }

    fn network(&self, through: Option<&str>, program: Option<&str>) -> Result<Value> {
        let view = self.watched()?;
        let vpn = |i: Option<&String>| {
            i.is_some_and(|i| view.interfaces.iter().any(|n| n.name == *i && n.medium == Medium::Vpn))
        };
        if let Some(t) = through.filter(|t| !["vpn", "not-vpn"].contains(t))
            && !view.interfaces.iter().any(|i| i.name == t)
        {
            let names: Vec<_> = view.interfaces.iter().map(|i| i.name.as_str()).collect();
            bail!("there is no network {t}. There are: {}", names.join(", "));
        }
        let fits = |i: Option<&String>| match through {
            None => true,
            Some("vpn") => vpn(i),
            Some("not-vpn") => !vpn(i),
            Some(name) => i.is_some_and(|i| i == name),
        };
        let asked = |p: &str| program.is_none_or(|x| p.to_lowercase().contains(&x.to_lowercase()));
        let speed = |v: Option<f64>| v.map(|v| format_value(Kind::Throughput, v));
        let mut list: Vec<_> = view
            .connections
            .iter()
            .filter(|c| c.scope != Scope::Here && fits(c.interface.as_ref()) && asked(&c.program))
            .collect();
        list.sort_by(|a, b| {
            let sum = |c: &crate::network::Connection| c.down.unwrap_or(0.0) + c.up.unwrap_or(0.0);
            sum(b).total_cmp(&sum(a))
        });
        let total = list.len();
        let connections: Vec<_> = list
            .iter()
            .take(30)
            .map(|c| json!({ "program": c.program, "with": format!("{} port {}", c.remote, c.port), "service": c.service, "began": if c.incoming { "by the other end" } else { "by this PC" }, "where": c.scope, "network": c.interface, "down": speed(c.down), "up": speed(c.up) }))
            .collect();
        let ports: Vec<_> = view
            .listening
            .iter()
            .filter(|l| !l.from.is_empty() && asked(&l.program))
            .take(30)
            .map(|l| json!({ "port": l.port, "protocol": if l.udp { "UDP" } else { "TCP" }, "program": l.program, "service": l.service, "open_to": l.from }))
            .collect();
        Ok(json!({
            "networks": view.interfaces.iter().map(|i| json!({ "name": i.name, "type": i.medium })).collect::<Vec<_>>(),
            "connections": connections, "connections_in_total": total, "ports_open_to_others": ports, "notes": view.notes,
        }))
    }

    fn watched(&self) -> Result<crate::network::View> {
        let Some(w) = self.hub.watcher() else {
            bail!("the network watch is off, or not possible on this system (settings: watch_network)")
        };
        // The first look takes a moment.
        let begin = Instant::now();
        while w.view().time == 0 && begin.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(w.view())
    }

    fn security(&self) -> Result<Value> {
        let view = self.watched()?;
        let list: Vec<_> = view
            .findings
            .iter()
            .map(|f| json!({ "status": f.status, "title": f.title, "detail": f.detail, "since": clock(f.since), "over_since": f.ended.map(clock), "user_expects_it": f.expected, "what_to_do": fixes(&f.fixes) }))
            .collect();
        Ok(json!({
            "findings": list, "notes": view.notes,
            "limits": "These checks look for a few known traces. No finding is a good sign, not proof.",
        }))
    }

    fn alerts(&self) -> Value {
        let (rules, events) = self.hub.alert_rules();
        let mut events = events;
        events.sort_by_key(|e| std::cmp::Reverse(e.time));
        json!({
            "active": self.hub.snapshot().alerts.iter().map(|a| format!("{}: {}", a.rule, a.describe())).collect::<Vec<_>>(),
            "rules": rules.iter().map(|r| json!({ "name": r.name, "sensor": r.sensor, "category": r.category, "kind": r.kind, "when": r.op, "value": r.threshold, "for_seconds": r.hold_secs, "on": r.enabled })).collect::<Vec<_>>(),
            "latest_events": events.iter().take(15).map(|e| format!("{} {} {}: {}", clock(e.time), if e.raised { "raised" } else { "over" }, e.rule, e.describe())).collect::<Vec<_>>(),
        })
    }

    fn alert_add(&self, args: &Map<String, Value>) -> Result<Value> {
        let s = self.known_sensor(text(args, "sensor").unwrap_or(""))?;
        let name = text(args, "name").unwrap_or("").to_string();
        let (mut rules, _) = self.hub.alert_rules();
        ensure!(rules.iter().all(|r| r.name != name), "there is already a rule \"{name}\"; choose another name");
        let threshold = number(args, "value")?.unwrap_or(0.0);
        rules.push(Rule {
            name: name.clone(),
            sensor: s.id.clone(),
            category: None,
            kind: None,
            op: if text(args, "when") == Some("below") { Op::Below } else { Op::Above },
            threshold,
            hold_secs: whole(args, "for_seconds")?.unwrap_or(10),
            enabled: true,
        });
        self.hub.set_alert_rules(rules)?;
        Ok(
            json!({ "added": name, "at": format_value(s.kind, threshold), "now": s.value.map(|v| format_value(s.kind, v)) }),
        )
    }

    fn alert_remove(&self, name: &str) -> Result<Value> {
        let (mut rules, _) = self.hub.alert_rules();
        let before = rules.len();
        rules.retain(|r| r.name != name);
        if rules.len() == before {
            let names: Vec<_> = rules.iter().map(|r| r.name.as_str()).collect();
            bail!("there is no rule \"{name}\". The rules are: {}", names.join("; "));
        }
        self.hub.set_alert_rules(rules)?;
        Ok(json!({ "removed": name }))
    }

    fn test_start(&self, args: &Map<String, Value>) -> Result<Value> {
        let test: Test = serde_json::from_value(args["test"].clone())?;
        let seconds = whole(args, "seconds")?.unwrap_or(60);
        ensure!(seconds <= LONGEST_TEST, "at most {LONGEST_TEST} seconds; longer tests are started on the Tests page");
        let run = stress::Config {
            test,
            seconds,
            threads: whole(args, "threads")?.map(|t| t as usize),
            gpus: whole(args, "gpu")?.map(|g| g as usize).into_iter().collect(),
            ..Default::default()
        };
        let name = run.describe();
        self.runner.start(vec![run], Duration::ZERO)?;
        Ok(
            json!({ "started": name, "seconds": seconds, "stops_by_itself_at": "CPU 95 °C, GPU 88 °C, or a wrong result", "next": "test_status with wait_seconds" }),
        )
    }

    fn test_status(&self, wait: u64, stopped: &dyn Fn() -> bool) -> Value {
        let begin = Instant::now();
        while self.runner.progress().is_some() && begin.elapsed() < Duration::from_secs(wait) && !stopped() {
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(p) = self.runner.progress() {
            let scores: Vec<_> = p.scores.iter().map(|s| format!("{:.2} {}", s.value, s.unit)).collect();
            return json!({ "running": p.name, "done": format!("{:.0} of {} s", p.elapsed, p.config.seconds), "wrong_results": p.errors, "scores_so_far": scores });
        }
        match self.runner.latest().last() {
            Some(r) => json!({ "running": null, "last_result": result(r) }),
            None => json!({ "running": null, "last_result": null, "next": "`reports` has older results" }),
        }
    }

    fn reports(&self, ids: &[String]) -> Result<Value> {
        let mut saved = self.runner.saved();
        saved.sort_by_key(|r| std::cmp::Reverse(r.started));
        if ids.is_empty() {
            return Ok(
                json!({ "in_total": saved.len(), "newest": saved.iter().take(12).map(result).collect::<Vec<_>>() }),
            );
        }
        if let Some(wrong) = ids.iter().find(|id| saved.iter().all(|r| r.id != **id)) {
            bail!("there is no saved result {wrong}; `reports` without arguments lists them");
        }
        saved.retain(|r| ids.contains(&r.id));
        Ok(json!({ "table": String::from_utf8_lossy(&export::comparison(&saved).write(Format::Md)?) }))
    }
}

fn result(r: &stress::Report) -> Value {
    json!({
        "id": r.id, "started": clock(r.started), "name": r.name, "outcome": r.outcome, "message": r.message,
        "ran": format!("{:.0} s", r.ran_seconds), "wrong_results": r.errors,
        "scores": r.scores.iter().map(|s| format!("{:.2} {}", s.value, s.unit)).collect::<Vec<_>>(),
        "slowed_down_by": r.throttling,
        "hottest": r.sensors.iter().filter(|s| s.kind == Kind::Temperature).max_by(|a, b| a.max.total_cmp(&b.max)).map(|s| format!("{} {}", s.label, format_value(s.kind, s.max))),
    })
}

fn skill(name: Option<&str>) -> Result<Value> {
    let Some(name) = name else {
        let list: Map<String, Value> = SKILLS.iter().map(|(n, s)| (n.to_string(), json!(about(s)))).collect();
        return Ok(json!({ "skills": list }));
    };
    match SKILLS.iter().find(|(n, _)| *n == name) {
        Some((n, s)) => Ok(json!({ "name": n, "text": body(s) })),
        None => {
            let names: Vec<_> = SKILLS.iter().map(|(n, _)| *n).collect();
            bail!("there is no skill {name}. The skills are: {}", names.join(", "))
        }
    }
}

fn cut(s: &str, most: usize) -> String {
    let short: String = s.chars().take(most).collect();
    if short.len() < s.len() { short + " …" } else { short }
}

fn docs(search: Option<&str>, page: Option<&str>) -> Result<Value> {
    let names = || DOCS.iter().map(|(n, _)| *n).collect::<Vec<_>>();
    if let Some(page) = page {
        return match DOCS.iter().find(|(n, _)| *n == page.trim_end_matches(".md")) {
            Some((n, t)) => Ok(json!({ "page": n, "text": cut(t, 9000) })),
            None => bail!("there is no page {page}. The pages are: {}", names().join(", ")),
        };
    }
    let Some(search) = search else { return Ok(json!({ "pages": names() })) };
    let words: Vec<String> = search.to_lowercase().split_whitespace().map(String::from).collect();
    let mut found: Vec<(usize, &str, &str)> = Vec::new();
    for (name, t) in DOCS {
        for part in t.split("\n## ") {
            let low = part.to_lowercase();
            let title = low.lines().next().unwrap_or("");
            let rating = words.iter().filter(|w| low.contains(*w)).count() * 2
                + words.iter().filter(|w| title.contains(*w)).count() * 3;
            if rating > 0 {
                found.push((rating, name, part));
            }
        }
    }
    ensure!(!found.is_empty(), "nothing found. The pages are: {}", names().join(", "));
    found.sort_by_key(|(rating, ..)| std::cmp::Reverse(*rating));
    Ok(
        json!({ "found": found.iter().take(4).map(|(_, n, t)| json!({ "page": n, "section": cut(t, 1800) })).collect::<Vec<_>>() }),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::Reading;
    use crate::providers::Poll;

    pub(crate) fn bench(folder: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("system-monitor-{folder}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let hub = Hub::new(crate::config::Config { data_dir: dir, ..Default::default() });
        let now = now_ms();
        for i in 0..60u64 {
            let heat = if i == 30 { 91.0 } else { 50.0 };
            let readings = vec![
                Reading::new("cpu/load", "Processor", "Total load", Category::Cpu, Kind::Load, 20.0),
                Reading::new("gpu/0/temp", "Card", "Core", Category::Gpu, Kind::Temperature, heat).limit(Some(95.0)),
            ];
            hub.ingest(now - (60 - i) * 1000, Poll { readings, ..Default::default() });
        }
        Bench::new(hub.clone(), Runner::new(hub))
    }

    fn call(b: &Bench, name: &str, args: Value) -> Result<Value> {
        b.call(name, &args, &|| false)
    }

    #[test]
    fn answers_carry_units_and_errors_help() {
        let b = bench("tools");
        let v = call(&b, "sensors", json!({ "search": "card" })).unwrap();
        assert_eq!(v["sensors"][0]["highest"], "91.0 °C");
        assert_eq!(v["sensors"][0]["limit"], "95.0 °C");
        let h = call(&b, "history", json!({ "sensors": "gpu/0/temp", "minutes": "5" })).unwrap();
        assert!(h["sensors"][0]["highest"].as_str().unwrap().starts_with("91.0 °C at "), "{h}");
        assert!(h["sensors"][0]["averages"].as_array().unwrap().len() <= 21);
        let wrong = |name: &str, args| call(&b, name, args).unwrap_err().to_string();
        assert!(wrong("history", json!({ "sensors": ["gpu/temperature"] })).contains("did you mean: gpu/0/temp"));
        assert!(wrong("history", json!({})).contains("needs the argument sensors"));
        assert!(wrong("sensors", json!({ "find": "x" })).contains("It takes: search, category, kind"));
        assert!(wrong("sensors", json!({ "kind": "heat" })).contains("temperature"));
        assert!(wrong("skill", json!({ "name": "x" })).contains("pc-is-slow"));
        assert!(wrong("test_start", json!({ "test": "cpu", "seconds": 5000 })).contains("at most 600"));
        assert!(wrong("disk_space", json!({ "folder": "home" })).contains("full path"));
        assert!(wrong("disk_space", json!({ "folder": std::env::temp_dir().join("no-such-folder") })).contains("scan"));
        assert!(wrong("format_disk", json!({})).contains("there is no tool"));
    }

    #[test]
    fn rules_come_and_go() {
        let b = bench("rules");
        let add = json!({ "name": "Card is hot", "sensor": "gpu/0/temp", "when": "above", "value": 80 });
        assert_eq!(call(&b, "alert_add", add.clone()).unwrap()["at"], "80.0 °C");
        assert!(call(&b, "alert_add", add).is_err());
        assert!(call(&b, "alerts", json!({})).unwrap().to_string().contains("Card is hot"));
        call(&b, "alert_remove", json!({ "name": "Card is hot" })).unwrap();
        assert!(call(&b, "alert_remove", json!({ "name": "Card is hot" })).is_err());
        let _ = std::fs::remove_dir_all(&b.hub.config.data_dir);
    }

    #[test]
    fn a_skill_header_goes_with_any_line_ends() {
        let skill = "---\nname: x\ndescription: Does it.\n---\n\n# Title\nText\n";
        assert_eq!((about(skill), body(skill)), ("Does it.", "# Title\nText"));
        let windows = skill.replace('\n', "\r\n");
        assert_eq!((about(&windows), body(&windows)), ("Does it.", "# Title\r\nText"));
    }

    #[test]
    fn skills_name_only_real_tools_and_pages() {
        for (name, text) in SKILLS {
            assert!(text.starts_with(&format!("---\nname: {name}\ndescription: ")), "{name}");
            assert!(!about(text).is_empty() && !body(text).starts_with("---"));
            for code in text.split('`').skip(1).step_by(2) {
                let word = code.split([' ', '(']).next().unwrap_or("");
                let like_a_tool = word.contains('_') && word.chars().all(|c| c.is_ascii_lowercase() || c == '_');
                // Anything else must at least be a field that some answer has.
                let known = find(word).is_some() || include_str!("tools.rs").contains(&format!("\"{word}\""));
                assert!(!like_a_tool || known, "{name} names {word}");
            }
        }
        for t in TOOLS {
            assert!(t.required.iter().all(|r| (t.arguments)().get(*r).is_some()), "{}", t.name);
        }
        assert!(docs(Some("alert phone"), None).unwrap()["found"][0]["page"] == "alerts");
    }
}
