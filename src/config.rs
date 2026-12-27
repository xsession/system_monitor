use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Time between polls, in milliseconds.
    pub interval_ms: u64,
    /// How many polls to keep for graphs.
    pub history: usize,
    /// Providers to turn off: system, battery, hwmon, rapl, disk-io, drm, nvidia, smart, lhm, components.
    pub disable: Vec<String>,
    /// LibreHardwareMonitor web server, the source of motherboard sensors on Windows.
    pub lhm_url: Option<String>,
    /// Program started when an alert is raised or cleared. Details arrive in SYSTEM_MONITOR_* variables.
    pub alert_command: Option<String>,
    /// Where logs, reports and alert rules are kept.
    pub data_dir: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            history: 3600,
            disable: Vec::new(),
            lhm_url: cfg!(windows).then(|| "http://127.0.0.1:8085/data.json".to_string()),
            alert_command: None,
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
