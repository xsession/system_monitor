//! Hardware that works, but not as well as it could: slow memory settings, a
//! screen below its refresh rate, a drive that is filling up.

use crate::drivers::{Finding, Fix, Status};
use crate::hub::{Hub, SensorView};
use crate::model::Kind;
use crate::util::now_ms;

const DAY: u64 = 86_400_000;

/// `unstable` tells that the PC crashed or reported hardware errors lately.
pub fn check(hub: &Hub, sensors: &[SensorView], unstable: bool) -> Vec<Finding> {
    let mut out = space(hub, sensors);
    out.extend(memory(&modules(), unstable));
    out.extend(screens().iter().filter_map(refresh));
    out.sort_by_key(|f| f.status);
    out
}

fn space(hub: &Hub, sensors: &[SensorView]) -> Vec<Finding> {
    let now = now_ms();
    let one = |s: &SensorView| {
        let used = s.value?;
        let ids = [s.id.clone()];
        let past = hub.archive().query(&ids, now.saturating_sub(30 * DAY), now, now, None);
        let first =
            past.series.get(&s.id).and_then(|v| past.times.iter().zip(v).find_map(|(t, v)| Some((*t, (*v)?[1]))));
        filling(&s.device, used, first.map(|(t, v)| (f64::from(v), (now - t.min(now)) as f64 / DAY as f64)))
    };
    let full = |s: &&SensorView| s.kind == Kind::Level && s.id.starts_with("disk/") && s.id.ends_with("/used-percent");
    sensors.iter().filter(full).filter_map(one).collect()
}

/// `past` is an earlier fill level and how many days ago that was.
fn filling(name: &str, used: f64, past: Option<(f64, f64)>) -> Option<Finding> {
    let free = 100.0 - used;
    let left = past
        .filter(|(before, days)| *days >= 7.0 && used - before >= 1.0)
        .map(|(before, days)| free / ((used - before) / days));
    let low = free < 10.0;
    if !low && left.is_none_or(|d| d > 60.0) {
        return None;
    }
    let mut detail = format!("{free:.0} % is free.");
    if let Some(days) = left {
        detail += &format!(" At the pace so far, it is full in about {} days.", days.max(1.0).round());
    }
    let fixes =
        vec![Fix::text("Delete or move what you no longer need. Systems and SSDs slow down on a nearly full drive.")];
    let status = if low { Status::Warning } else { Status::Info };
    Some(Finding {
        title: format!("{name} is {}", if low { "nearly full" } else { "filling up" }),
        status,
        detail,
        fixes,
    })
}

// ---------------------------------------------------------------- memory

#[derive(Debug, Default, Clone, PartialEq)]
struct Module {
    /// Megatransfers per second it runs at and says it can do. Zero is unknown.
    running: u32,
    rated: u32,
    part: String,
}

/// Part numbers often carry the speed of the overclocking profile, as in "F4-3600C16".
fn speed_in(part: &str) -> Option<u32> {
    let b = part.as_bytes();
    (0..b.len().saturating_sub(5)).find_map(|i| {
        let digits = b[i..i + 4].iter().all(u8::is_ascii_digit) && b[i + 4].eq_ignore_ascii_case(&b'c');
        let clean = b[i + 5].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_digit());
        let speed = part.get(i..i + 4)?.parse().ok()?;
        (digits && clean && (1600..=9999).contains(&speed)).then_some(speed)
    })
}

fn memory(modules: &[Module], unstable: bool) -> Option<Finding> {
    let best = |m: &Module| m.rated.max(speed_in(&m.part).unwrap_or(0));
    let running = modules.iter().map(|m| m.running).filter(|s| *s > 0).min()?;
    // All modules run at the pace of the slowest.
    let possible = modules.iter().map(best).min()?;
    // Speeds are rounded differently: 2666 and 2667 are the same.
    if possible > running + running / 50 {
        let mut fixes = vec![Fix::text(
            "In the BIOS setup, turn on the memory profile (XMP, EXPO or DOCP), then run the memory test here.",
        )];
        let mut detail = format!("It runs at {running} MT/s and is sold as {possible} MT/s.");
        if unstable {
            detail += " This PC had crashes or hardware errors lately, so find their cause first.";
            fixes.clear();
        } else {
            detail += " The processor or board may not allow more. A profile above the processor's own limit is an \
                       overclock: it can make the PC unstable and may affect the warranty.";
        }
        return Some(Finding { title: "Memory runs below its speed".into(), status: Status::Info, detail, fixes });
    }
    (modules.len() == 1).then(|| Finding {
        title: "Only one memory module".into(),
        status: Status::Info,
        detail:
            "Two equal modules in the right slots double the memory bandwidth, which helps integrated graphics most."
                .into(),
        fixes: Vec::new(),
    })
}

#[cfg(target_os = "linux")]
fn modules() -> Vec<Module> {
    let limit = std::time::Duration::from_secs(10);
    from_udev(&crate::util::run("udevadm", &["info", "/sys/class/dmi/id"], limit).unwrap_or_default())
}

/// systemd publishes the memory table for everyone to read.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn from_udev(text: &str) -> Vec<Module> {
    let mut found: std::collections::BTreeMap<u32, Module> = Default::default();
    for line in text.lines() {
        let Some((key, value)) = line.strip_prefix("E: MEMORY_DEVICE_").and_then(|l| l.split_once('=')) else {
            continue;
        };
        let Some((index, field)) = key.split_once('_').and_then(|(i, f)| Some((i.parse().ok()?, f))) else { continue };
        let m = found.entry(index).or_default();
        match field {
            "SPEED_MTS" => m.rated = value.parse().unwrap_or(0),
            "CONFIGURED_SPEED_MTS" => m.running = value.parse().unwrap_or(0),
            "PART_NUMBER" => m.part = value.trim().into(),
            _ => {}
        }
    }
    // Empty slots have no speed.
    found.into_values().filter(|m| m.running > 0 || m.rated > 0).collect()
}

#[cfg(windows)]
fn modules() -> Vec<Module> {
    const SCRIPT: &str = "Get-CimInstance Win32_PhysicalMemory | ForEach-Object { \"$($_.ConfiguredClockSpeed)|$($_.Speed)|$($_.PartNumber)\" }";
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    let text = crate::util::run("powershell.exe", &args, std::time::Duration::from_secs(40)).unwrap_or_default();
    let one = |l: &str| {
        let mut parts = l.trim().splitn(3, '|');
        let mut number = || parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let (running, rated) = (number(), number());
        Some(Module { running, rated, part: parts.next()?.trim().into() })
    };
    text.lines().filter_map(one).collect()
}

/// Apple solders its memory, and phones have none to change.
#[cfg(not(any(target_os = "linux", windows)))]
fn modules() -> Vec<Module> {
    Vec::new()
}

// ---------------------------------------------------------------- screens

#[derive(Debug, PartialEq)]
struct Screen {
    name: String,
    mode: String,
    now: f64,
    /// The fastest rate at the same resolution.
    best: f64,
}

fn refresh(s: &Screen) -> Option<Finding> {
    if s.now < 1.0 || s.best < s.now * 1.1 {
        return None;
    }
    // Laptops often do this on purpose to save the battery.
    let own = ["eDP", "LVDS"].iter().any(|p| s.name.starts_with(p));
    let mut fixes = vec![Fix::text(
        "Choose the higher rate in the system's display settings. If it is missing there, try another cable or port.",
    )];
    if cfg!(target_os = "linux") {
        let command = format!("xrandr --output {} --mode {} --rate {:.2}", s.name, s.mode, s.best);
        fixes.push(Fix::command("Or, until the next restart:", command));
    }
    Some(Finding {
        title: format!("Screen {} runs at {:.0} Hz", s.name, s.now),
        status: if own { Status::Info } else { Status::Warning },
        detail: format!("It can show {:.0} Hz at the same resolution.", s.best),
        fixes,
    })
}

#[cfg(target_os = "linux")]
fn screens() -> Vec<Screen> {
    // Under Wayland, xrandr describes a stand-in rather than the screen.
    let x11 = std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none();
    let ask = || crate::util::run("xrandr", &["--current"], std::time::Duration::from_secs(10)).ok();
    x11.then(ask).flatten().map(|t| from_xrandr(&t)).unwrap_or_default()
}

/// Rates follow each resolution, and `*` marks the one in use.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn from_xrandr(text: &str) -> Vec<Screen> {
    let mut out: Vec<Screen> = Vec::new();
    let mut name = None;
    for line in text.lines() {
        if !line.starts_with(' ') {
            let mut words = line.split_whitespace();
            name = words.next().filter(|_| words.next() == Some("connected"));
            continue;
        }
        let (Some(name), Some(mode)) = (name, line.split_whitespace().next()) else { continue };
        let mut rates = Vec::new();
        let mut now = None;
        for word in line.split_whitespace().skip(1) {
            if let Ok(rate) = word.trim_end_matches(['*', '+']).parse::<f64>() {
                rates.push(rate);
                now = now.or(word.contains('*').then_some(rate));
            }
        }
        if let Some(now) = now {
            let best = rates.into_iter().fold(now, f64::max);
            out.push(Screen { name: name.into(), mode: mode.into(), now, best });
        }
    }
    out
}

#[cfg(windows)]
fn screens() -> Vec<Screen> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW,
        EnumDisplaySettingsExW,
    };
    let mut out = Vec::new();
    for index in 0..16 {
        // SAFETY: both structures are plain data for which all zeroes is valid,
        // and each carries its own size, as the functions ask.
        unsafe {
            let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
            device.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), index, &mut device, 0) == 0 {
                break;
            }
            if device.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
                continue;
            }
            let read = |number| {
                let mut mode: DEVMODEW = std::mem::zeroed();
                mode.dmSize = size_of::<DEVMODEW>() as u16;
                (EnumDisplaySettingsExW(device.DeviceName.as_ptr(), number, &mut mode, 0) != 0).then_some(mode)
            };
            let Some(now) = read(ENUM_CURRENT_SETTINGS) else { continue };
            let size = |m: &DEVMODEW| (m.dmPelsWidth, m.dmPelsHeight);
            let modes = (0..10_000).map_while(read).filter(|m| size(m) == size(&now));
            let best = modes.map(|m| m.dmDisplayFrequency).fold(now.dmDisplayFrequency, u32::max);
            let end = device.DeviceName.iter().position(|c| *c == 0).unwrap_or(device.DeviceName.len());
            let name = String::from_utf16_lossy(&device.DeviceName[..end]);
            out.push(Screen {
                name: name.trim_start_matches(r"\\.\DISPLAY").into(),
                mode: format!("{}x{}", now.dmPelsWidth, now.dmPelsHeight),
                now: f64::from(now.dmDisplayFrequency),
                best: f64::from(best),
            });
        }
    }
    out
}

#[cfg(not(any(target_os = "linux", windows)))]
fn screens() -> Vec<Screen> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_below_its_speed() {
        let m = |running, rated, part: &str| Module { running, rated, part: part.into() };
        assert_eq!(speed_in("KHX2666C15S4/16G"), Some(2666));
        assert_eq!(speed_in("CMK32GX5M2B6000C36"), Some(6000));
        assert_eq!((speed_in("M471A2K43CB1-CTD"), speed_in("")), (None, None));
        let slow = memory(&[m(2133, 2133, "F4-3600C16-8G"), m(2133, 2133, "F4-3600C16-8G")], false).unwrap();
        assert!(slow.detail.contains("2133") && slow.detail.contains("3600") && slow.fixes.len() == 1);
        assert!(memory(&[m(2133, 2133, "F4-3600C16-8G")], true).unwrap().fixes.is_empty());
        // The slower module holds the faster one back.
        assert_eq!(memory(&[m(2400, 2400, "F4-2400C16"), m(2400, 2400, "KHX2666C15S4")], false), None);
        assert_eq!(memory(&[m(2667, 2666, ""), m(2667, 2666, "")], false), None);
        assert!(memory(&[m(3200, 3200, "")], false).unwrap().title.contains("one memory module"));
        assert_eq!(memory(&[], false), None);
        let text = "E: MEMORY_DEVICE_0_SPEED_MTS=2400\nE: MEMORY_DEVICE_0_CONFIGURED_SPEED_MTS=2133\nE: MEMORY_DEVICE_0_PART_NUMBER=AB \nE: MEMORY_DEVICE_1_LOCATOR=B2\n";
        assert_eq!(from_udev(text), [m(2133, 2400, "AB")]);
    }

    #[test]
    fn screens_below_their_rate() {
        let text = "Screen 0: minimum 8 x 8\nDP-0 disconnected (normal)\nDP-2 connected primary 2560x1440+0+0\n   2560x1440     59.95*+ 143.91   120.00  \n   1920x1080     60.00   239.00\neDP-1 connected\n   1920x1080     60.03*+  60.03\n";
        let got = from_xrandr(text);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].now, got[0].best), (59.95, 143.91));
        assert!(refresh(&got[0]).is_some_and(|f| f.status == Status::Warning) && refresh(&got[1]).is_none());
    }

    #[test]
    fn drives_that_fill_up() {
        assert_eq!(filling("C", 50.0, None), None);
        assert_eq!(filling("C", 95.0, None).unwrap().status, Status::Warning);
        let soon = filling("C", 80.0, Some((70.0, 10.0))).unwrap();
        assert!(soon.status == Status::Info && soon.detail.contains("about 20 days"), "{}", soon.detail);
        assert_eq!(filling("C", 50.0, Some((49.0, 30.0))), None);
        assert_eq!(filling("C", 80.0, Some((70.0, 2.0))), None, "two days say little");
    }
}
