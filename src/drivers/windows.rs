//! Windows: Plug and Play devices, their signed drivers and problem codes.

use std::collections::HashMap;

use serde_json::Value;

use super::{Device, Fix, Report, Status};

/// One query returns both tables as JSON.
#[cfg_attr(not(windows), allow(dead_code))]
const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ProgressPreference = 'SilentlyContinue'
$e = Get-CimInstance Win32_PnPEntity | Select-Object DeviceID, Name, PNPClass, Service, ConfigManagerErrorCode
$d = Get-CimInstance Win32_PnPSignedDriver | Select-Object DeviceID, DriverVersion, DriverProviderName, InfName, IsSigned,
  @{n='Date'; e={ if ($_.DriverDate) { $_.DriverDate.ToString('yyyy-MM-dd') } }}
@{ entities = @($e); drivers = @($d) } | ConvertTo-Json -Depth 4 -Compress
"#;

#[cfg(windows)]
pub fn scan() -> Report {
    use std::time::Duration;
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    let text = crate::util::run("powershell.exe", &args, Duration::from_secs(90));
    match text.and_then(|t| Ok(serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}'))?)) {
        Ok(json) => parse(&json),
        Err(e) => {
            Report { notes: vec![format!("Windows did not return the device list: {e:#}")], ..Default::default() }
        }
    }
}

/// Meaning and remedy for Device Manager problem codes.
fn problem(code: u64) -> (Status, &'static str, Vec<Fix>) {
    let update = || {
        Fix::text(
            "Install the driver from the device or PC maker's support page, or look under Windows Update > Advanced options > Optional updates.",
        )
    };
    let rescan = || Fix::command("Let Windows look for hardware changes (as administrator).", "pnputil /scan-devices");
    let reinstall =
        || Fix::text("In Device Manager, choose Uninstall device, then restart so that Windows installs it again.");
    match code {
        1 => (Status::Failed, "The device is not configured correctly.", vec![update()]),
        3 => (Status::Failed, "The driver may be corrupted, or memory is running low.", vec![reinstall(), update()]),
        10 => (Status::Failed, "The device cannot start.", vec![update(), reinstall()]),
        12 => (
            Status::Failed,
            "The device cannot find enough free resources.",
            vec![Fix::text(
                "Disable a conflicting device, or update the BIOS. For large GPUs, turn on Above 4G Decoding in the BIOS.",
            )],
        ),
        14 => (
            Status::Warning,
            "The device needs a restart to work.",
            vec![Fix::command("Restart the PC.", "shutdown /r /t 0")],
        ),
        18 => (Status::Failed, "The driver has to be reinstalled.", vec![reinstall(), update()]),
        19 => (Status::Failed, "The device's registry settings are damaged.", vec![reinstall()]),
        21 => (
            Status::Warning,
            "Windows is removing the device.",
            vec![Fix::text("Wait a few seconds, then restart the PC if it stays.")],
        ),
        22 => (
            Status::Info,
            "The device is turned off in Device Manager.",
            vec![Fix::text("If you need it, choose Enable device in Device Manager.")],
        ),
        24 => (Status::Failed, "The device is absent, broken or lacks a driver.", vec![rescan(), update()]),
        28 => (Status::Missing, "No driver is installed.", vec![update(), rescan()]),
        29 => (
            Status::Warning,
            "The device is turned off in the BIOS.",
            vec![Fix::text("Turn the device on in the BIOS setup.")],
        ),
        31 | 32 | 37 | 39 => (Status::Failed, "Windows cannot load the driver.", vec![update(), reinstall()]),
        43 => (
            Status::Failed,
            "The device reported a failure and was stopped.",
            vec![
                Fix::text(
                    "Unplug it or shut the PC down fully, then try again. If it persists, reinstall the driver; the hardware may be faulty.",
                ),
                update(),
            ],
        ),
        45 => (Status::Info, "The device is not connected right now.", vec![]),
        48 => (Status::Failed, "Windows blocked the driver because it causes problems.", vec![update()]),
        52 => (Status::Failed, "Windows cannot verify the driver's signature.", vec![update()]),
        _ => (Status::Failed, "Windows reports a problem with this device.", vec![update(), reinstall()]),
    }
}

/// A single result arrives as an object instead of an array.
fn rows(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![v],
        _ => Vec::new(),
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn parse(json: &Value) -> Report {
    let text = |v: &Value, key: &str| v[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let drivers: HashMap<String, &Value> =
        rows(&json["drivers"]).into_iter().filter_map(|d| Some((text(d, "DeviceID")?.to_lowercase(), d))).collect();
    let mut report = Report { system: "Windows".into(), ..Default::default() };
    for e in rows(&json["entities"]) {
        let Some(id) = text(e, "DeviceID") else { continue };
        let driver = drivers.get(&id.to_lowercase()).copied();
        let code = e["ConfigManagerErrorCode"].as_u64().unwrap_or(0);
        // Software-only entries are noise unless they are broken.
        let software = id.starts_with("SWD\\") || id.starts_with("ROOT\\") || id.starts_with("HTREE\\");
        if code == 0 && (software || driver.is_none()) {
            continue;
        }
        let name = text(e, "Name").unwrap_or_else(|| "Unknown device".into());
        let mut device = Device::new(id, name, text(e, "PNPClass").unwrap_or_else(|| "Other".into()));
        device.driver = text(e, "Service").or_else(|| driver.and_then(|d| text(d, "InfName")));
        if let Some(d) = driver {
            device.provider = text(d, "DriverProviderName");
            device.version = text(d, "DriverVersion").map(|v| match text(d, "Date") {
                Some(date) => format!("{v} ({date})"),
                None => v,
            });
            if d["IsSigned"].as_bool() == Some(false) {
                device.report(
                    Status::Warning,
                    "The driver is not signed.",
                    [Fix::text("Prefer a signed driver from the maker's website.")],
                );
            }
        }
        if code != 0 {
            let (status, text, fixes) = problem(code);
            device.report(status, format!("{text} (code {code})"), fixes);
        }
        report.devices.push(device);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn joins_devices_with_drivers_and_explains_codes() {
        let r = parse(&json!({
            "entities": [
                {"DeviceID":"PCI\\VEN_10DE","Name":"GeForce","PNPClass":"Display","Service":"nvlddmkm","ConfigManagerErrorCode":43},
                {"DeviceID":"USB\\X","Name":null,"PNPClass":null,"Service":null,"ConfigManagerErrorCode":28},
                {"DeviceID":"SWD\\Y","Name":"Soft","ConfigManagerErrorCode":0},
                {"DeviceID":"PCI\\OK","Name":"LAN","PNPClass":"Net","Service":"rt","ConfigManagerErrorCode":0}],
            "drivers": [
                {"DeviceID":"pci\\ven_10de","DriverVersion":"32.0.1","DriverProviderName":"NVIDIA","Date":"2026-01-02","IsSigned":true},
                {"DeviceID":"PCI\\OK","DriverVersion":"1.0","IsSigned":false}]}));
        assert_eq!(r.devices.len(), 3);
        assert_eq!(r.devices[0].status, Status::Failed);
        assert_eq!(r.devices[0].version.as_deref(), Some("32.0.1 (2026-01-02)"));
        assert_eq!((r.devices[1].status, r.devices[1].name.as_str()), (Status::Missing, "Unknown device"));
        assert_eq!(r.devices[2].status, Status::Warning);
        assert_eq!(r.problems(), 3);
    }

    #[test]
    fn a_single_row_is_not_an_array() {
        let r = parse(&json!({"entities": {"DeviceID":"USB\\X","ConfigManagerErrorCode":28}, "drivers": null}));
        assert_eq!(r.devices.len(), 1);
    }
}
