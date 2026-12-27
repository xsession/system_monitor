//! Values from the user's own programs and files, named in the settings file.

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use super::Poll;
use crate::model::{Category, Kind, Reading};
use crate::util;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub name: String,
    /// The program and its arguments. No shell is involved.
    #[serde(default)]
    pub command: Vec<String>,
    /// A file to read instead.
    #[serde(default)]
    pub file: Option<std::path::PathBuf>,
    /// Seconds between two runs.
    #[serde(default = "minute")]
    pub seconds: u64,
    #[serde(default = "count")]
    pub kind: Kind,
    #[serde(default = "board")]
    pub category: Category,
}

fn minute() -> u64 {
    60
}
fn count() -> Kind {
    Kind::Count
}
fn board() -> Category {
    Category::Board
}

/// Letters and digits only, for use in a sensor id.
fn slug(name: &str) -> String {
    name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect()
}

impl Script {
    pub fn key(&self) -> String {
        slug(&self.name)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty() && self.name.len() <= 100, "a [[script]] needs a name");
        ensure!(
            self.command.is_empty() != self.file.is_none(),
            "script \"{}\" needs either a command or a file",
            self.name
        );
        ensure!((1..=86_400).contains(&self.seconds), "script \"{}\" needs 1 to 86400 seconds", self.name);
        Ok(())
    }

    fn text(&self) -> Result<String> {
        if let Some(file) = &self.file {
            return util::read(file).with_context(|| format!("{} is empty or unreadable", file.display()));
        }
        let (program, args) = self.command.split_first().context("no command")?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let done = util::exec(program, &args, None, Duration::from_secs(self.seconds.clamp(5, 60)))?;
        ensure!(done.success, "it failed: {}", done.stderr.lines().next().unwrap_or("no message"));
        Ok(done.stdout)
    }

    /// One number, or lines such as "Boiler = 54.5".
    fn parse(&self, text: &str) -> Result<Vec<Reading>> {
        let number = |t: &str| t.split_whitespace().next()?.parse::<f64>().ok().filter(|v| v.is_finite());
        let mut out = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()).take(100) {
            let id = format!("script/{}", self.key());
            let new = |id, name: &str, v| Reading::new(id, self.name.clone(), name, self.category, self.kind, v);
            if let Some(v) = number(line) {
                out.push(new(id, "Value", v));
            } else if let Some((label, v)) =
                line.rsplit_once(['=', ':']).and_then(|(l, v)| Some((l.trim(), number(v)?)))
            {
                out.push(new(format!("{id}/{}", slug(label)), label, v));
            } else {
                bail!("\"{}\" is not a number", line.chars().take(60).collect::<String>());
            }
        }
        ensure!(!out.is_empty(), "it printed nothing");
        Ok(out)
    }
}

pub fn poll(script: &Script, out: &mut Poll) -> bool {
    match script.text().and_then(|t| script.parse(&t)) {
        Ok(readings) => {
            out.readings = readings;
            true
        }
        Err(e) => {
            out.notes.push(format!("Script \"{}\": {e:#}", script.name));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(extra: &str) -> Script {
        toml::from_str(&format!("name = 'Boiler Room'\n{extra}")).unwrap()
    }

    #[test]
    fn reads_one_number_or_many() {
        let s = script("command = ['x']\nkind = 'temperature'");
        s.validate().unwrap();
        let one = s.parse("54.5 °C\n").unwrap();
        assert_eq!((one[0].id.as_str(), one[0].value, one[0].kind), ("script/boiler-room", 54.5, Kind::Temperature));
        let many = s.parse("Water in = 40\nWater out: 55.5\n").unwrap();
        assert_eq!((many[1].id.as_str(), many[1].name.as_str()), ("script/boiler-room/water-out", "Water out"));
        assert!(s.parse("oops").is_err() && s.parse("").is_err() && s.parse("NaN").is_err());
        assert!(script("").validate().is_err());
        assert!(script("command = ['x']\nfile = 'y'").validate().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn failures_become_notes() {
        let mut out = Poll::default();
        assert!(poll(&script("command = ['echo', '7']"), &mut out));
        assert_eq!(out.readings[0].value, 7.0);
        let mut out = Poll::default();
        assert!(!poll(&script("command = ['false']"), &mut out));
        assert!(out.notes[0].contains("Boiler Room"));
    }
}
