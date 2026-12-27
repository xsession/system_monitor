use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

pub fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// Run a helper program with a deadline and return its stdout. The exit status
/// is ignored on purpose: smartctl, for one, reports findings through it.
pub fn run(program: &str, args: &[&str], timeout: Duration) -> Result<String> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    command.env("LC_ALL", "C");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().with_context(|| format!("could not start {program}"))?;
    let mut stdout = child.stdout.take().context("no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let started = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{program} did not finish within {} s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    reader.join().map_err(|_| anyhow::anyhow!("could not read the output of {program}"))
}

/// Contents of a small text file (sysfs, procfs), trimmed. None if unreadable or empty.
pub fn read(path: impl AsRef<Path>) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!text.is_empty()).then(|| text.to_string())
}

pub fn read_num(path: impl AsRef<Path>) -> Option<f64> {
    read(path)?.parse().ok()
}

/// Case-insensitive match where `*` stands for any run of characters.
pub fn glob(pattern: &str, text: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let text = text.to_lowercase();
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let Some(mut rest) = text.strip_prefix(parts[0]) else { return false };
    for part in &parts[1..parts.len() - 1] {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(parts[parts.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globbing() {
        assert!(glob("cpu/*", "cpu/load"));
        assert!(glob("*temp*", "hwmon/coretemp/temp1"));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*bc", "ab"));
        assert!(!glob("ab*b", "ab"));
        assert!(glob("exact", "EXACT"));
        assert!(!glob("exact", "exactly"));
    }

    #[cfg(unix)]
    #[test]
    fn slow_helpers_are_killed() {
        let started = Instant::now();
        assert!(run("sleep", &["5"], Duration::from_millis(100)).is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(run("echo", &["hi"], Duration::from_secs(2)).unwrap().trim(), "hi");
    }
}
