//! Looking into the system and changing it: its log, its services and its settings. Every change
//! is written down with what undoes it. Changes that need them get the rights of the administrator
//! from the system, one by one; this program never keeps them.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::hub::lock;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
use windows as os;

#[cfg(not(any(target_os = "linux", windows)))]
mod os {
    //! Elsewhere the page is not offered.
    use super::*;
    const NOT: &str = "this is only there on Linux and Windows";
    pub const STORES: [(&str, &str); 0] = [];
    pub fn log(_: &Query) -> Result<Log> {
        anyhow::bail!(NOT)
    }
    pub fn services(_: bool) -> Result<Vec<Service>> {
        anyhow::bail!(NOT)
    }
    pub fn service(_: bool, _: &str) -> Result<About> {
        anyhow::bail!(NOT)
    }
    pub fn tree(_: &str, _: &str) -> Result<Tree> {
        anyhow::bail!(NOT)
    }
    pub fn read_file(_: &str) -> Result<String> {
        anyhow::bail!(NOT)
    }
    pub fn plan(_: &Change) -> Result<Plan> {
        anyhow::bail!(NOT)
    }
    pub fn carry_out(_: &Change) -> Result<()> {
        anyhow::bail!(NOT)
    }
    pub fn as_administrator(_: &Change) -> Result<()> {
        anyhow::bail!(NOT)
    }
}

/// What to show of the log.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Query {
    /// "kernel", "system" or "own"; on Windows the name of a log.
    pub source: String,
    /// 0 for this start, 1 for the one before.
    pub start: u32,
    /// The least serious level that is shown: 3 errors, 4 warnings, 6 everything but details.
    pub level: Option<u8>,
    pub unit: String,
    pub text: String,
    pub lines: usize,
    /// Only what came after this entry.
    pub after: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub time: u64,
    /// As in syslog: 0 to 3 are errors, 4 is a warning, 7 a detail.
    pub level: u8,
    pub from: String,
    pub unit: String,
    pub text: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Log {
    pub lines: Vec<Line>,
    /// Ask for what came after this.
    pub after: String,
    /// What the user should know about it, such as that much is hidden.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    pub name: String,
    pub about: String,
    /// "active", "inactive", "failed" and others.
    pub state: String,
    pub detail: String,
    /// Whether it starts by itself: "enabled", "disabled", "static", "masked", "manual"…
    pub start: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub service: Service,
    pub facts: Vec<(String, String)>,
    /// Its description file, to read.
    pub text: String,
    /// The user's own additions, which can be edited.
    pub own: Option<String>,
    /// What stopping it means, for those where that hurts.
    pub care: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub name: String,
    pub kind: String,
    pub value: String,
    /// Why it cannot be changed.
    pub fixed: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tree {
    pub folders: Vec<String>,
    pub settings: Vec<Setting>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Act {
    Start,
    Stop,
    Restart,
    Reload,
    /// Start by itself from now on.
    Enable,
    Disable,
    /// Not even others may start it.
    Mask,
    Unmask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Service {
        own: bool,
        name: String,
        act: Act,
    },
    /// The user's additions to a service. `was` is what was read before; nothing removes them.
    Additions {
        own: bool,
        name: String,
        text: Option<String>,
        was: Option<String>,
    },
    /// Without a value the setting is deleted, or gets its default back.
    Set {
        store: String,
        path: String,
        name: String,
        kind: String,
        value: Option<String>,
        was: Option<String>,
    },
    /// The text of a file with settings.
    File {
        path: String,
        text: String,
        was: String,
    },
    /// A folder in the registry.
    NewKey {
        path: String,
    },
    DeleteKey {
        path: String,
    },
    /// Bring a deleted folder back from its copy.
    Import {
        file: String,
    },
}

/// What a change means.
#[derive(Debug, Serialize)]
pub struct Plan {
    pub text: String,
    /// The system asks for the password.
    pub administrator: bool,
    pub care: Option<String>,
    pub undo: Option<Change>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Done {
    pub time: u64,
    pub text: String,
    pub undo: Option<Change>,
    #[serde(default)]
    pub undone: bool,
}

pub const TEXT_LIMIT: usize = 1 << 20;

/// Names of units and services: nothing that a program could take for an option or a path.
pub fn good_name(name: &str) -> Result<()> {
    let fine = |c: char| c.is_ascii_alphanumeric() || "@:._-\\ $".contains(c);
    ensure!(
        !name.is_empty() && name.len() < 256 && name.chars().all(fine) && !name.starts_with(['-', '.', ' ']),
        "“{name}” is no name of a service"
    );
    Ok(())
}

pub fn stores() -> &'static [(&'static str, &'static str)] {
    &os::STORES
}
pub fn log(q: &Query) -> Result<Log> {
    os::log(q)
}
pub fn services(own: bool) -> Result<Vec<Service>> {
    os::services(own)
}
pub fn service(own: bool, name: &str) -> Result<About> {
    good_name(name)?;
    os::service(own, name)
}
pub fn tree(store: &str, path: &str) -> Result<Tree> {
    os::tree(store, path)
}

/// The text of a file with settings.
pub fn file(path: &str) -> Result<String> {
    os::read_file(path)
}

/// The part that was given the rights of the administrator. On Windows the change comes with the
/// command, as nothing can be sent to such a program.
pub fn serve(work: Option<&str>) -> Result<()> {
    #[cfg(windows)]
    if let Some(w) = work {
        return os::carry_out(&serde_json::from_str(&os::unhex(w)?)?);
    }
    ensure!(work.is_none(), "this is only for Windows");
    // Says that the password was right.
    println!("{{}}");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let change = serde_json::from_str(&line).context("no change was given");
    if let Err(e) = change.and_then(|c| os::carry_out(&c)) {
        println!("{}", serde_json::json!({ "error": format!("{e:#}") }));
    }
    Ok(())
}

pub struct Controller {
    book: PathBuf,
    busy: Mutex<()>,
}

impl Controller {
    pub fn new(data: &Path) -> Self {
        Self { book: data.join("system-changes.jsonl"), busy: Mutex::default() }
    }

    pub fn plan(&self, change: &Change) -> Result<Plan> {
        os::plan(change)
    }

    pub fn apply(&self, change: &Change) -> Result<Done> {
        let _one = self.busy.try_lock().ok().context("another change is waiting for its password")?;
        let plan = os::plan(change)?;
        #[cfg(windows)]
        if let (Change::DeleteKey { path }, Some(Change::Import { file })) = (change, &plan.undo) {
            os::save(path, file)?;
        }
        if plan.administrator {
            os::as_administrator(change)?
        } else {
            os::carry_out(change)?
        }
        let done = Done { time: crate::util::now_ms(), text: plan.text, undo: plan.undo, undone: false };
        self.write(&done).context("it is changed, but could not be written down")?;
        Ok(done)
    }

    /// Take back a change of the list.
    pub fn undo(&self, time: u64) -> Result<Done> {
        let old = self.changes().into_iter().find(|d| d.time == time).context("there is no such change")?;
        ensure!(!old.undone, "this was taken back already");
        let done = self.apply(old.undo.as_ref().context("this cannot be taken back")?)?;
        self.write(&Done { undone: true, ..old })?;
        Ok(done)
    }

    /// The changes, newest first. A later line about the same one replaces it.
    pub fn changes(&self) -> Vec<Done> {
        let text = std::fs::read_to_string(&self.book).unwrap_or_default();
        let mut all: Vec<Done> = Vec::new();
        for d in text.lines().filter_map(|l| serde_json::from_str::<Done>(l).ok()) {
            match all.iter_mut().find(|o| o.time == d.time) {
                Some(o) => *o = d,
                None => all.push(d),
            }
        }
        all.sort_by_key(|d| std::cmp::Reverse(d.time));
        all.truncate(500);
        all
    }

    fn write(&self, done: &Done) -> Result<()> {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = lock(&ONE);
        if let Some(dir) = self.book.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut open = std::fs::OpenOptions::new();
        open.create(true).append(true);
        // Old settings are nobody else's business.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        writeln!(open.open(&self.book)?, "{}", serde_json::to_string(done)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_could_be_something_else() {
        for good in ["ssh.service", "user@1000.service", "dev-disk-by\\x2duuid.swap", "MSSQL$ONE", "Print Spooler"] {
            good_name(good).unwrap();
        }
        for bad in ["", "-H", "../x", "a/b", "a;b", "a\nb", "a'b", "a\"b"] {
            assert!(good_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn changes_are_remembered() {
        let dir = std::env::temp_dir().join(format!("system-monitor-control-{}", std::process::id()));
        let c = Controller::new(&dir);
        let one = Done { time: 1, text: "a".into(), undo: Some(Change::NewKey { path: "x".into() }), undone: false };
        c.write(&one).unwrap();
        c.write(&Done { time: 2, text: "b".into(), undo: None, undone: false }).unwrap();
        c.write(&Done { undone: true, ..one }).unwrap();
        let all = c.changes();
        assert_eq!(all.iter().map(|d| (d.time, d.undone)).collect::<Vec<_>>(), [(2, false), (1, true)]);
        assert!(c.undo(1).unwrap_err().to_string().contains("already"));
        assert!(c.undo(2).unwrap_err().to_string().contains("cannot"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
