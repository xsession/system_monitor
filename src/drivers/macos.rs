//! macOS: Apple's drivers ship with the system, so the interesting ones are
//! third-party kernel and system extensions.

use super::{Device, Fix, Status};

#[cfg(target_os = "macos")]
pub fn scan() -> super::Report {
    use std::time::Duration;
    let limit = Duration::from_secs(30);
    let mut report = super::Report {
        system: "macOS. Drivers for built-in hardware are part of the system and update with it.".into(),
        ..Default::default()
    };
    match crate::util::run("kmutil", &["showloaded", "--list-only"], limit) {
        Ok(text) => report.devices.extend(kexts(&text)),
        Err(e) => report.notes.push(format!("Could not list kernel extensions: {e:#}")),
    }
    match crate::util::run("systemextensionsctl", &["list"], limit) {
        Ok(text) => report.devices.extend(system_extensions(&text)),
        Err(e) => report.notes.push(format!("Could not list system extensions: {e:#}")),
    }
    report
}

/// "  180    0 0xffff 0x1000 0x1000 com.maker.driver (1.2.3) UUID <...>"
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn kexts(text: &str) -> Vec<Device> {
    let mut out = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(at) =
            words.iter().position(|w| w.matches('.').count() >= 2 && w.starts_with(|c: char| c.is_alphabetic()))
        else {
            continue;
        };
        let id = words[at];
        if id.starts_with("com.apple.") {
            continue;
        }
        let mut d = Device::new(id, id, "Kernel extension");
        d.driver = Some(id.to_string());
        d.version = words.get(at + 1).map(|v| v.trim_matches(['(', ')']).to_string());
        d.report(
            Status::Info,
            "A third-party kernel extension. Apple is phasing these out.",
            [Fix::text("Check whether the maker offers a version that uses a system extension.")],
        );
        out.push(d);
    }
    out
}

/// "*  *  TEAMID  com.maker.ext (1.0/1)  Name  [activated enabled]"
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn system_extensions(text: &str) -> Vec<Device> {
    let mut out = Vec::new();
    for line in text.lines() {
        let (Some(open), Some(state_at)) = (line.find(" ("), line.rfind('[')) else { continue };
        let Some(close) = line[open..].find(')').map(|i| i + open).filter(|c| *c < state_at) else { continue };
        let Some(id) = line[..open].split_whitespace().last().filter(|i| i.contains('.')) else { continue };
        let state = line[state_at..].trim().trim_matches(['[', ']']);
        let name = line[close + 1..state_at].trim();
        let mut d = Device::new(id, if name.is_empty() { id } else { name }, "System extension");
        d.driver = Some(id.to_string());
        d.version = Some(line[open + 2..close].to_string());
        if state.contains("waiting for user") {
            d.report(
                Status::Failed,
                "Waiting for your approval.",
                [Fix::text("Allow it in System Settings > General > Login Items & Extensions.")],
            );
        } else if state.contains("terminated") {
            d.report(Status::Info, "Left over; it goes away after a restart.", []);
        } else if state != "activated enabled" {
            d.report(Status::Warning, format!("State: {state}"), []);
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_third_party_extensions() {
        let k = kexts(
            "Index Refs Address Size Wired Name (Version) UUID\n  1 0 0 0x1 0x1 com.apple.kpi.bsd (24.0.0) A <>\n 180 0 0xf 0x1 0x1 com.maker.driver (1.2.3) B <1 2>\n",
        );
        assert_eq!(k.len(), 1);
        assert_eq!(k[0].version.as_deref(), Some("1.2.3"));
        let s = system_extensions(
            "1 extension(s)\nenabled\tactive\tteamID\tbundleID (version)\tname\t[state]\n*\t*\tABC\tcom.maker.ext (1.0/1)\tMaker Ext\t[activated waiting for user]\n",
        );
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].name.as_str(), s[0].status), ("Maker Ext", Status::Failed));
    }
}
