//! Are there newer drivers or firmware? Asks the system's own update service,
//! only when told to, and never installs anything.

#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::drivers::{Finding, Fix, Status};
use crate::util;

#[derive(Debug, Default, Serialize)]
pub struct Updates {
    pub time: u64,
    pub updates: Vec<Finding>,
    pub notes: Vec<String>,
}

pub fn check() -> Updates {
    let mut out = Updates { time: util::now_ms(), ..Default::default() };
    #[cfg(target_os = "linux")]
    linux(&mut out);
    #[cfg(windows)]
    windows(&mut out);
    #[cfg(target_os = "macos")]
    macos(&mut out);
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    out.notes.push("This system updates its drivers and firmware itself.".into());
    out
}

fn found(title: String, detail: String, fix: Fix) -> Finding {
    Finding { title, status: Status::Info, detail, fixes: vec![fix] }
}

#[cfg(target_os = "linux")]
fn linux(out: &mut Updates) {
    // Only the lists that the system fetched itself; this does not go online.
    let ask = |command: &str| {
        util::run("fwupdmgr", &[command, "--json", "--no-metadata-check"], Duration::from_secs(60))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    };
    match ask("get-updates") {
        Some(v) => {
            out.updates.extend(firmware(&v));
            let devices = ask("get-devices").unwrap_or_default();
            let unknown = uncovered(&devices);
            if !unknown.is_empty() {
                out.notes.push(format!(
                    "The firmware service has no information on: {}. Look at the makers' sites.",
                    unknown.join(", ")
                ));
            }
            out.notes.push("The firmware list is as new as its last refresh. To renew it: fwupdmgr refresh".into());
        }
        None => out.notes.push("Firmware updates need fwupd. Install the fwupd package to see them.".into()),
    }
    let limit = Duration::from_secs(40);
    if let Ok(text) = util::run("apt", &["list", "--upgradable"], limit) {
        out.updates.extend(packages(&text));
        out.notes.push("The package list is as new as its last refresh. To renew it: sudo apt update".into());
    } else if let Ok(text) = util::run("pacman", &["-Qu"], limit) {
        out.updates.extend(packages(&text));
        out.notes.push("The package list is as new as its last refresh.".into());
    } else {
        out.notes.push("Driver packages are only compared on systems with apt or pacman.".into());
    }
}

/// `fwupdmgr get-updates --json`
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn firmware(v: &Value) -> Vec<Finding> {
    let one = |d: &Value| {
        let new = &d["Releases"][0];
        let name = [d["Vendor"].as_str(), d["Name"].as_str()].map(|t| t.unwrap_or("").trim()).join(" ");
        let version = |v: &Value| v["Version"].as_str().unwrap_or("?").to_string();
        let mut detail = format!("{} is installed, {} is available.", version(d), version(new));
        if let Some(s) = new["Summary"].as_str() {
            detail += &format!(" {}.", s.trim_end_matches('.'));
        }
        if let Some(u) = new["Urgency"].as_str().filter(|u| matches!(*u, "high" | "critical")) {
            detail += &format!(" The maker rates it {u}.");
        }
        new.is_object().then(|| {
            let fix = Fix::command(
                "Install it with the PC plugged in, and do not switch it off meanwhile.",
                format!("fwupdmgr update {}", d["DeviceId"].as_str().unwrap_or("")).trim_end(),
            );
            found(format!("Firmware: {}", name.trim()), detail, fix)
        })
    };
    v["Devices"].as_array().into_iter().flatten().filter_map(one).collect()
}

/// Devices whose firmware could be updated, if only the maker published it there.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn uncovered(v: &Value) -> Vec<String> {
    let has = |d: &Value, flag: &str| d["Flags"].as_array().is_some_and(|f| f.iter().any(|x| x == flag));
    let mut names: Vec<String> = v["Devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| has(d, "updatable") && !has(d, "supported"))
        .filter_map(|d| d["Name"].as_str().map(String::from))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Lines of `apt list --upgradable` or `pacman -Qu` that concern drivers.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn packages(text: &str) -> Vec<Finding> {
    let one = |line: &str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (package, old, new, command) = match words[..] {
            [name, new, _, "[upgradable", "from:", old] => {
                let name = name.split('/').next()?;
                (name, old.trim_end_matches(']'), new, format!("sudo apt install --only-upgrade {name}"))
            }
            [name, old, "->", new, ..] => (name, old, new, "sudo pacman -Syu".to_string()),
            _ => return None,
        };
        crate::incidents::is_driver(package).then(|| {
            let detail = format!("{old} is installed, {new} is available.");
            found(format!("Driver package: {package}"), detail, Fix::command("Install it:", command))
        })
    };
    text.lines().filter_map(one).collect()
}

/// Search only. Windows Update may lag behind the makers.
#[cfg_attr(not(windows), allow(dead_code))]
const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ProgressPreference = 'SilentlyContinue'
$ErrorActionPreference = 'Stop'
$s = (New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher()
$found = foreach ($q in "IsInstalled=0 and Type='Driver'", "IsInstalled=0 and Type='Driver' and BrowseOnly=1") {
  $s.Search($q).Updates | ForEach-Object {
    @{ title = "$($_.Title)"; maker = "$($_.DriverManufacturer)"; model = "$($_.DriverModel)"; problem = [int]$_.DeviceProblemNumber
       date = $(if ($_.DriverVerDate) { $_.DriverVerDate.ToString('yyyy-MM-dd') } else { '' }) }
  }
}
ConvertTo-Json @($found) -Depth 3 -Compress
"#;

#[cfg(windows)]
fn windows(out: &mut Updates) {
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    let answer = util::exec("powershell.exe", &args, None, Duration::from_secs(300));
    match answer {
        Ok(a) if a.success => {
            let json = serde_json::from_str(a.stdout.trim_start_matches('\u{feff}').trim()).unwrap_or_default();
            out.updates = offered(&json);
            out.notes.push(
                "This is what Windows Update offers. The makers of graphics cards often have newer drivers on their sites."
                    .into(),
            );
        }
        Ok(a) => out.notes.push(format!(
            "Windows Update did not answer: {}",
            a.stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("no message").trim()
        )),
        Err(e) => out.notes.push(format!("Windows Update did not answer: {e:#}")),
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn offered(v: &Value) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    // A list of one arrives as the thing itself.
    let list = v.as_array().map_or(std::slice::from_ref(v), Vec::as_slice);
    for u in list {
        let text = |k: &str| u[k].as_str().unwrap_or("").trim().to_string();
        let title = text("title");
        if title.is_empty() || out.iter().any(|f| f.title == title) {
            continue;
        }
        let model = [text("maker"), text("model")].join(" ");
        let date = text("date");
        let mut detail = format!("For {}, dated {}.", model.trim(), if date.is_empty() { "unknown" } else { &date });
        let mut f = found(
            title,
            String::new(),
            Fix::text("Open Settings > Windows Update > Advanced options > Optional updates > Driver updates."),
        );
        if u["problem"].as_u64().unwrap_or(0) > 0 {
            f.status = Status::Warning;
            detail += " The device has a problem now, which this may fix.";
        }
        f.detail = detail;
        out.push(f);
    }
    out
}

#[cfg(target_os = "macos")]
fn macos(out: &mut Updates) {
    match util::exec("softwareupdate", &["--list"], None, Duration::from_secs(180)) {
        Ok(a) => out.updates = pending(&format!("{}\n{}", a.stdout, a.stderr)),
        Err(e) => out.notes.push(format!("Software Update did not answer: {e:#}")),
    }
    out.notes.push("Apple delivers drivers and firmware with macOS updates.".into());
}

/// `softwareupdate --list`
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn pending(text: &str) -> Vec<Finding> {
    let one = |line: &str| {
        let title = line.trim().strip_prefix("Title: ")?.split(',').next()?.to_string();
        let fix = Fix::text("Open System Settings > General > Software Update.");
        Some(found(title, "macOS offers this update. It can include drivers and firmware.".into(), fix))
    };
    text.lines().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_firmware_lists() {
        let v = json!({"Devices":[{"Name":"KEK CA","Vendor":"Microsoft","Version":"2011","DeviceId":"b7",
            "Flags":["updatable","supported"],"Releases":[{"Version":"2023","Summary":"Key","Urgency":"high"}]},
            {"Name":"Dock","Flags":["updatable"]},{"Name":"CPU","Flags":["internal"]}]});
        let got = firmware(&v);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "Firmware: Microsoft KEK CA");
        assert_eq!(got[0].detail, "2011 is installed, 2023 is available. Key. The maker rates it high.");
        assert_eq!(got[0].fixes[0].command.as_deref(), Some("fwupdmgr update b7"));
        assert_eq!(uncovered(&v), ["Dock"]);
        assert!(firmware(&json!({"Error":{"Message":"No updates"}})).is_empty());
    }

    #[test]
    fn picks_driver_packages() {
        let apt = "Listing...\nchatgpt/stable 2 amd64 [upgradable from: 1]\n\
                   linux-image-generic/noble-updates 6.8.0-163 amd64 [upgradable from: 6.8.0-155]\n";
        let got = packages(apt);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].detail, "6.8.0-155 is installed, 6.8.0-163 is available.");
        assert_eq!(packages("nano 1 -> 2\nlinux 6.1-1 -> 6.2-1\n").len(), 1);
    }

    #[test]
    fn reads_windows_and_macos_offers() {
        let one = json!({"title":"Intel - Net - 1.2","maker":"Intel","model":"AX200","date":"2026-01-02","problem":28});
        let got = offered(&one);
        assert_eq!((got.len(), got[0].status), (1, Status::Warning));
        assert_eq!(offered(&json!([one, one])).len(), 1);
        assert!(offered(&Value::Null).is_empty());
        let mac = "* Label: macOS 26.2\n\tTitle: macOS Tahoe 26.2, Version: 26.2, Size: 3KiB, Recommended: YES,\n";
        assert_eq!(pending(mac)[0].title, "macOS Tahoe 26.2");
    }
}
