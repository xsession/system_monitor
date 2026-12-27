//! LibreHardwareMonitor / Open Hardware Monitor web server. Reading motherboard
//! chips on Windows takes a signed kernel driver; LHM has one, so we ask it.

use std::time::Duration;

use serde_json::Value;

use super::Poll;
use crate::model::{Category, Kind, Reading};

pub fn poll(url: &str, skip_nvidia: bool, out: &mut Poll) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(5))).build().into();
    let body = agent.get(url).call().and_then(|mut r| r.body_mut().read_to_string());
    match body.map_err(|e| e.to_string()).and_then(|b| serde_json::from_str(&b).map_err(|e| e.to_string())) {
        Ok(tree) => {
            out.readings = parse(&tree, skip_nvidia);
            true
        }
        // Not running is the normal case when it was never set up by hand.
        Err(e) => {
            if !cfg!(windows) {
                out.notes.push(format!("LibreHardwareMonitor at {url}: {e}"));
            }
            false
        }
    }
}

struct Hardware<'a> {
    name: &'a str,
    category: Category,
}

pub fn parse(tree: &Value, skip_nvidia: bool) -> Vec<Reading> {
    let mut out = Vec::new();
    walk(tree, None, "", skip_nvidia, &mut out);
    out
}

fn category(image: &str) -> Option<Category> {
    let has = |words: &[&str]| words.iter().any(|w| image.contains(w));
    Some(if has(&["nvidia", "ati", "amd-gpu", "gpu", "intel-gpu"]) {
        Category::Gpu
    } else if has(&["cpu"]) {
        Category::Cpu
    } else if has(&["ram"]) {
        Category::Memory
    } else if has(&["hdd", "ssd", "nvme"]) {
        Category::Storage
    } else if has(&["nic"]) {
        Category::Network
    } else if has(&["battery"]) {
        Category::Battery
    } else if has(&["mainboard", "chip", "bigng", "psu", "power-supply", "ec"]) {
        Category::Board
    } else {
        return None;
    })
}

fn walk<'a>(node: &'a Value, hardware: Option<&Hardware<'a>>, path: &str, skip_nvidia: bool, out: &mut Vec<Reading>) {
    let text = node["Text"].as_str().unwrap_or("");
    let children = node["Children"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if children.is_empty() {
        let Some(hw) = hardware else { return };
        let Some((kind, value)) = node["Value"].as_str().and_then(quantity) else { return };
        let id = match node["SensorId"].as_str().filter(|s| !s.is_empty()) {
            Some(id) => format!("lhm{id}"),
            None => format!("lhm{path}/{text}"),
        };
        // Fan duty and valve positions share the % sign with load.
        let kind = if kind == Kind::Load && !path.ends_with("/Load") { Kind::Level } else { kind };
        out.push(Reading::new(id, hw.name, text, hw.category, kind, value));
        return;
    }
    let image = node["ImageURL"].as_str().unwrap_or("").rsplit('/').next().unwrap_or("").to_lowercase();
    if skip_nvidia && image.contains("nvidia") {
        return; // Already read, in more detail, through NVML.
    }
    let found = category(&image).map(|category| Hardware { name: text, category });
    let path = format!("{path}/{text}");
    for child in children {
        walk(child, found.as_ref().or(hardware), &path, skip_nvidia, out);
    }
}

/// "45,3 °C" -> Temperature 45.3. The decimal separator follows the PC's locale.
fn quantity(text: &str) -> Option<(Kind, f64)> {
    let text = text.trim();
    let split = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+')))?;
    let value: f64 = text[..split].replace(',', ".").parse().ok()?;
    const KI: f64 = 1024.0;
    Some(match text[split..].trim() {
        "°C" => (Kind::Temperature, value),
        "°F" => (Kind::Temperature, (value - 32.0) / 1.8),
        "V" => (Kind::Voltage, value),
        "A" => (Kind::Current, value),
        "mA" => (Kind::Current, value / 1e3),
        "W" => (Kind::Power, value),
        "mWh" => (Kind::Energy, value / 1e3),
        "RPM" => (Kind::Fan, value),
        "MHz" => (Kind::Clock, value),
        "%" => (Kind::Load, value),
        "MB" => (Kind::Data, value * KI * KI),
        "GB" => (Kind::Data, value * KI * KI * KI),
        "B/s" => (Kind::Throughput, value),
        "KB/s" => (Kind::Throughput, value * KI),
        "MB/s" => (Kind::Throughput, value * KI * KI),
        "GB/s" => (Kind::Throughput, value * KI * KI * KI),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_sensor_tree() {
        let tree = json!({"Text":"Sensor","Children":[{"Text":"PC","ImageURL":"images_icon/computer.png","Children":[
            {"Text":"Nuvoton NCT6798D","ImageURL":"images_icon/chip.png","Children":[
                {"Text":"Fans","ImageURL":"images_icon/fan.png","Children":[
                    {"Text":"Fan #1","Value":"1204 RPM","SensorId":"/lpc/nct6798d/fan/0","Children":[]}]},
                {"Text":"Controls","ImageURL":"images_icon/control.png","Children":[
                    {"Text":"Fan #1","Value":"41,2 %","Children":[]}]}]},
            {"Text":"NVIDIA RTX","ImageURL":"images_icon/nvidia.png","Children":[
                {"Text":"Temperatures","Children":[{"Text":"Core","Value":"60.0 °C","Children":[]}]}]}]}]});
        let r = parse(&tree, true);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].id.as_str(), r[0].kind, r[0].value), ("lhm/lpc/nct6798d/fan/0", Kind::Fan, 1204.0));
        assert_eq!((r[1].kind, r[1].value, r[1].category), (Kind::Level, 41.2, Category::Board));
        assert_eq!(parse(&tree, false).len(), 3);
    }

    #[test]
    fn units() {
        assert_eq!(quantity("1,5 KB/s"), Some((Kind::Throughput, 1536.0)));
        assert_eq!(quantity("-"), None);
        assert_eq!(quantity("212.0 °F"), Some((Kind::Temperature, 100.0)));
    }
}
