//! Start the monitor when the user signs in: one file or registry value in the
//! user's own account, so no administrator rights are needed.

use std::path::Path;
#[cfg(not(windows))]
use std::path::PathBuf;

use anyhow::{Context, Result};

/// The command line to run at sign-in.
fn command(config: Option<&Path>) -> Result<Vec<String>> {
    let program = std::env::current_exe().context("could not find this program's own path")?;
    let mut out = vec![program.to_string_lossy().into_owned()];
    if let Some(c) = config {
        out.extend(["--config".into(), std::path::absolute(c)?.to_string_lossy().into_owned()]);
    }
    out.extend(["serve", "--no-open", "--background"].map(String::from));
    Ok(out)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::util::exec;
    use anyhow::ensure;

    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "System Monitor";

    fn reg(args: &[&str]) -> Result<bool> {
        Ok(exec("reg.exe", args, None, std::time::Duration::from_secs(15))?.success)
    }

    pub fn is_on() -> bool {
        reg(&["query", KEY, "/v", NAME]).unwrap_or(false)
    }

    pub fn on(command: &[String]) -> Result<String> {
        let line: Vec<String> = command.iter().map(|c| format!("\"{c}\"")).collect();
        ensure!(reg(&["add", KEY, "/v", NAME, "/t", "REG_SZ", "/d", &line.join(" "), "/f"])?, "the registry refused");
        Ok(format!(r"{KEY}\{NAME}"))
    }

    pub fn off() -> Result<()> {
        ensure!(!is_on() || reg(&["delete", KEY, "/v", NAME, "/f"])?, "the registry refused");
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    fn file() -> Result<PathBuf> {
        if cfg!(target_os = "macos") {
            let home = dirs::home_dir().context("there is no home folder")?;
            return Ok(home.join("Library/LaunchAgents/io.github.xsession.system-monitor.plist"));
        }
        Ok(dirs::config_dir().context("there is no config folder")?.join("autostart/system-monitor.desktop"))
    }

    pub fn is_on() -> bool {
        file().is_ok_and(|f| f.exists())
    }

    pub fn on(command: &[String]) -> Result<String> {
        let path = file()?;
        std::fs::create_dir_all(path.parent().context("no folder")?)?;
        let text = if cfg!(target_os = "macos") { plist(command) } else { desktop(command) };
        std::fs::write(&path, text).with_context(|| format!("could not write {}", path.display()))?;
        Ok(path.display().to_string())
    }

    pub fn off() -> Result<()> {
        let path = file()?;
        if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("could not delete {}", path.display()))?;
        }
        Ok(())
    }
}

/// See the Desktop Entry Specification, "The Exec key", for the escaping.
#[cfg_attr(windows, allow(dead_code))]
fn desktop(command: &[String]) -> String {
    let quote = |c: &String| {
        let mut out = String::from("\"");
        for ch in c.chars() {
            match ch {
                // Escaped once for the quotes and once more for the file format.
                '"' | '`' | '$' => out.extend(['\\', '\\', ch]),
                '\\' => out.push_str("\\\\\\\\"),
                '%' => out.push_str("%%"),
                _ => out.push(ch),
            }
        }
        out + "\""
    };
    let line: Vec<String> = command.iter().map(quote).collect();
    format!(
        "[Desktop Entry]\nType=Application\nName=System Monitor\nExec={}\nTerminal=false\nNoDisplay=true\n",
        line.join(" ")
    )
}

#[cfg_attr(windows, allow(dead_code))]
fn plist(command: &[String]) -> String {
    let escape = |c: &String| c.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let arguments: String = command.iter().map(|c| format!("    <string>{}</string>\n", escape(c))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>io.github.xsession.system-monitor</string>\n  \
         <key>ProgramArguments</key>\n  <array>\n{arguments}  </array>\n  <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n"
    )
}

pub fn is_on() -> bool {
    platform::is_on()
}

/// Returns where the setting was made.
pub fn turn_on(config: Option<&Path>) -> Result<String> {
    platform::on(&command(config)?)
}

pub fn turn_off() -> Result<()> {
    platform::off()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_escaped() {
        let c = ["/opt/my \"app\"/100%/$x".to_string(), "serve".to_string()];
        assert!(desktop(&c).contains(r#"Exec="/opt/my \\"app\\"/100%%/\\$x" "serve""#), "{}", desktop(&c));
        assert!(plist(&["/a&b".to_string()]).contains("<string>/a&amp;b</string>"));
    }
}
