//! Sensors of other PCs that run System Monitor with a network address and a token.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::Poll;
use crate::config::Remote;
use crate::model::{Category, Kind, Reading};

pub fn poll(remote: &Remote, out: &mut Poll) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(5))).build().into();
    let mut request = agent.get(format!("{}/api/snapshot", remote.url.trim_end_matches('/')));
    if let Some(token) = &remote.token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let answer = request.call().and_then(|mut r| r.body_mut().read_to_string()).map_err(|e| e.to_string());
    match answer.and_then(|b| serde_json::from_str(&b).map_err(|e| e.to_string())) {
        Ok(v) => {
            out.readings = parse(&remote.name, &v);
            out.readings.push(online(&remote.name, true));
            true
        }
        Err(e) => {
            out.readings.push(online(&remote.name, false));
            out.notes.push(format!("{} at {} does not answer: {e}", remote.name, remote.url));
            false
        }
    }
}

fn online(name: &str, yes: bool) -> Reading {
    let value = f64::from(u8::from(yes));
    Reading::new(
        format!("remote/{name}/online"),
        format!("{name}: connection"),
        "Answers",
        Category::Network,
        Kind::Count,
        value,
    )
}

fn parse(name: &str, snapshot: &Value) -> Vec<Reading> {
    let reading = |s: &Value| {
        let text = |k: &str| s[k].as_str();
        let id = text("id")?;
        if id.starts_with("remote/") {
            return None; // Two PCs watching each other would never stop growing.
        }
        let category = Category::deserialize(&s["category"]).ok()?;
        let kind = Kind::deserialize(&s["kind"]).ok()?;
        let device = format!("{name}: {}", text("device")?);
        let r =
            Reading::new(format!("remote/{name}/{id}"), device, text("name")?, category, kind, s["value"].as_f64()?);
        Some(r.limit(s["limit"].as_f64()))
    };
    snapshot["sensors"].as_array().into_iter().flatten().filter_map(reading).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_over_readings_but_not_those_of_third_machines() {
        let sensor = |id: &str, value: Value| serde_json::json!({ "id": id, "device": "CPU", "name": "Load", "category": "cpu", "kind": "load", "value": value, "limit": null });
        let list =
            [sensor("cpu/load", 12.5.into()), sensor("gone", Value::Null), sensor("remote/b/cpu/load", 1.0.into())];
        let got = parse("nas", &serde_json::json!({ "sensors": list }));
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].id.as_str(), got[0].device.as_str(), got[0].value),
            ("remote/nas/cpu/load", "nas: CPU", 12.5)
        );
    }
}
