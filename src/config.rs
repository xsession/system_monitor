use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::mqtt::Broker;
use crate::notify::Target;
use crate::providers::script::Script;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Time between polls, in milliseconds.
    pub interval_ms: u64,
    /// How many polls to keep for graphs.
    pub history: usize,
    /// Providers to turn off: system, battery, hwmon, rapl, disk-io, drm, nvidia, smart, lhm, components, errors.
    pub disable: Vec<String>,
    /// LibreHardwareMonitor web server, the source of motherboard sensors on Windows.
    pub lhm_url: Option<String>,
    /// Other PCs running System Monitor, whose sensors are shown here too.
    pub remotes: Vec<Remote>,
    /// Program started when an alert is raised or cleared. Details arrive in SYSTEM_MONITOR_* variables.
    pub alert_command: Option<String>,
    /// Phones and chats told about alerts.
    pub notify: Vec<Target>,
    /// Days of history to keep on disk; 0 keeps none.
    pub history_days: u64,
    /// Whether the history and the alerts name the programs that were busy.
    pub record_programs: bool,
    /// Whether the dashboard may end the user's programs and unload models.
    pub end_programs: bool,
    /// Whether the dashboard may delete files the user points at, and change partitions.
    pub delete_files: bool,
    /// Whether to watch connections and look for signs of malware and break-ins.
    pub watch_network: bool,
    /// Values from the user's own programs and files.
    pub script: Vec<Script>,
    /// Where to send sensors for Home Assistant.
    pub mqtt: Option<Broker>,
    /// Where logs, reports and alert rules are kept.
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remote {
    pub name: String,
    /// Such as http://192.168.1.20:8642
    pub url: String,
    pub token: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            history: 3600,
            disable: Vec::new(),
            lhm_url: cfg!(windows).then(|| "http://127.0.0.1:8085/data.json".to_string()),
            remotes: Vec::new(),
            alert_command: None,
            notify: Vec::new(),
            history_days: 90,
            record_programs: true,
            end_programs: true,
            delete_files: true,
            watch_network: true,
            script: Vec::new(),
            mqtt: None,
            data_dir: dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("system-monitor"),
        }
    }
}

impl Config {
    pub fn default_path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("system-monitor").join("config.toml"))
    }

    /// A file named explicitly must exist; the default one is optional.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let (path, required) = match path {
            Some(p) => (p.to_path_buf(), true),
            None => match Self::default_path() {
                Some(p) => (p, false),
                None => return Ok(Self::default()),
            },
        };
        if !required && !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path).with_context(|| format!("could not read {}", path.display()))?;
        let mut config: Self = toml::from_str(&text).with_context(|| format!("invalid config {}", path.display()))?;
        for (i, r) in config.remotes.iter().enumerate() {
            ensure!(!r.name.is_empty() && !r.name.contains('/'), "a remote needs a name without slashes");
            ensure!(config.remotes[..i].iter().all(|o| o.name != r.name), "two remotes are named \"{}\"", r.name);
            ensure!(r.url.starts_with("http://"), "the address of {} must start with http://", r.name);
        }
        for t in &config.notify {
            t.validate()?;
        }
        for (i, s) in config.script.iter().enumerate() {
            s.validate()?;
            ensure!(config.script[..i].iter().all(|o| o.key() != s.key()), "two scripts are named \"{}\"", s.name);
        }
        if let Some(b) = &config.mqtt {
            b.validate()?;
        }
        config.history_days = config.history_days.min(3650);
        config.interval_ms = config.interval_ms.clamp(250, 60_000);
        config.history = config.history.clamp(60, 86_400);
        Ok(config)
    }

    pub fn enabled(&self, provider: &str) -> bool {
        !self.disable.iter().any(|d| d.eq_ignore_ascii_case(provider))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults_and_typos_are_rejected() {
        let c: Config = toml::from_str("interval_ms = 500\ndisable = ['NVIDIA']").unwrap();
        assert_eq!((c.interval_ms, c.history), (500, 3600));
        assert!(!c.enabled("nvidia") && c.enabled("hwmon"));
        assert!(toml::from_str::<Config>("intervall = 5").is_err());
    }
}
