//! Drive health through smartctl (smartmontools), when it is installed.

use std::time::Duration;

use serde_json::Value;

use super::Poll;
use crate::model::{Category, Kind, Reading};
use crate::util::run;

const TIMEOUT: Duration = Duration::from_secs(20);

pub fn poll(out: &mut Poll) -> bool {
    let Ok(text) = run("smartctl", &["--scan", "-j"], TIMEOUT) else {
        out.notes.push("Drive health needs smartctl. Install the smartmontools package to see it.".into());
        return true;
    };
    let scan: Value = serde_json::from_str(&text).unwrap_or_default();
    let mut denied = false;
    for d in scan["devices"].as_array().into_iter().flatten() {
        let (Some(name), Some(kind)) = (d["name"].as_str(), d["type"].as_str()) else { continue };
        // "-n standby" leaves sleeping disks asleep.
        let Ok(text) = run("smartctl", &["-j", "-a", "-n", "standby", "-d", kind, name], TIMEOUT) else { continue };
        let Ok(report) = serde_json::from_str::<Value>(&text) else { continue };
        // The disk service of the desktop may tell it without rights.
        let other = permission_denied(&report).then(|| crate::disks::drive::udisks(name));
        denied |= matches!(other, Some(None));
        out.readings.extend(parse(&other.flatten().unwrap_or(report), name));
    }
    if denied {
        out.notes
            .push("Not every drive tells its health (SMART) without administrator rights. Click it on the Hardware page to read it with your password.".into());
    }
    true
}

fn permission_denied(report: &Value) -> bool {
    let messages = report["smartctl"]["messages"].as_array();
    messages.into_iter().flatten().any(|m| {
        let text = m["string"].as_str().unwrap_or("");
        text.contains("Permission denied") || text.contains("Access is denied")
    })
}

fn parse(report: &Value, name: &str) -> Vec<Reading> {
    let model = report["model_name"].as_str().unwrap_or(name);
    let device = format!("{model} ({name})");
    // /dev/sda may be another drive tomorrow. The serial number stays private.
    let key = match report["serial_number"].as_str() {
        Some(serial) => {
            let hash = |h: u64, b: u8| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            format!("{:08x}", model.bytes().chain(serial.bytes()).fold(0xcbf2_9ce4_8422_2325, hash) as u32)
        }
        None => name.trim_start_matches("/dev/").replace('/', "-"),
    };
    let mut out = Vec::new();
    let mut add = |id: &str, label: &str, kind, value: Option<f64>| {
        if let Some(value) = value {
            let id = format!("smart/{key}/{id}");
            out.push(Reading::new(id, device.clone(), label, Category::Storage, kind, value));
        }
    };
    let healthy = report["smart_status"]["passed"].as_bool();
    add("failing", "Failure predicted", Kind::Count, healthy.map(|ok| f64::from(u8::from(!ok))));
    add("temperature", "Temperature", Kind::Temperature, report["temperature"]["current"].as_f64());
    let hours = report["power_on_time"]["hours"].as_f64();
    add("hours", "Powered on", Kind::Duration, hours.map(|h| h * 3600.0));
    add("cycles", "Power cycles", Kind::Count, report["power_cycle_count"].as_f64());
    let nvme = &report["nvme_smart_health_information_log"];
    add("wear", "Life used", Kind::Level, nvme["percentage_used"].as_f64());
    add("spare", "Spare blocks left", Kind::Level, nvme["available_spare"].as_f64());
    add("spare-limit", "Spare blocks needed", Kind::Level, nvme["available_spare_threshold"].as_f64());
    add(
        "warnings",
        "Drive warnings",
        Kind::Count,
        nvme["critical_warning"].as_f64().map(|w| f64::from((w as u8).count_ones())),
    );
    add("media-errors", "Media errors", Kind::Count, nvme["media_errors"].as_f64());
    // NVMe counts in units of 1000 sectors of 512 bytes.
    let written = nvme["data_units_written"].as_f64();
    add("written", "Total written", Kind::Data, written.map(|u| u * 512_000.0));
    // The counters that foretell a failure best, in one figure to watch.
    let mut errors = nvme["media_errors"].as_f64();
    for a in report["ata_smart_attributes"]["table"].as_array().into_iter().flatten() {
        let (key, label) = match a["id"].as_u64() {
            Some(5) => ("reallocated", "Reallocated sectors"),
            Some(187) => ("reported", "Errors it could not correct"),
            Some(197) => ("pending", "Pending sectors"),
            Some(198) => ("uncorrectable", "Uncorrectable sectors"),
            Some(199) => ("crc", "Cable (CRC) errors"),
            _ => continue,
        };
        let raw = a["raw"]["value"].as_f64();
        add(key, label, Kind::Count, raw);
        // Some makers pack several numbers into one; those are no plain count.
        if let Some(n) = raw.filter(|n| *n < 1e7 && key != "crc") {
            errors = Some(errors.unwrap_or(0.0) + n);
        }
    }
    add("errors", "Errors and bad sectors", Kind::Count, errors);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_ata_and_nvme_reports() {
        let ata = json!({"model_name":"Disk","smart_status":{"passed":false},"temperature":{"current":38},
            "ata_smart_attributes":{"table":[{"id":5,"raw":{"value":12}},{"id":9,"raw":{"value":1}}]}});
        let r = parse(&ata, "/dev/sda");
        let get = |id: &str| r.iter().find(|r| r.id == format!("smart/sda/{id}")).map(|r| r.value);
        assert_eq!((get("failing"), get("temperature"), get("reallocated")), (Some(1.0), Some(38.0), Some(12.0)));
        assert_eq!(get("wear"), None);
        let named = json!({"model_name":"Disk","serial_number":"S-123","temperature":{"current":38}});
        let (a, b) = (parse(&named, "/dev/sda"), parse(&named, "/dev/sdb"));
        assert!(a[0].id == b[0].id && !a[0].id.contains("123") && !a[0].id.contains("sda"), "{}", a[0].id);
        assert_eq!(get("errors"), Some(12.0));
        let nvme = json!({"nvme_smart_health_information_log":{"percentage_used":3,"data_units_written":2}});
        assert_eq!(parse(&nvme, "/dev/nvme0").iter().map(|r| r.value).collect::<Vec<_>>(), [3.0, 1_024_000.0]);
        assert!(permission_denied(&json!({"smartctl":{"messages":[{"string":"open failed: Permission denied"}]}})));
    }
}
