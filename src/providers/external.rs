//! Readings pushed in from outside the core. The Android app uses this for
//! values only its Java APIs may read (battery, thermal status, memory).

use std::sync::Mutex;

use anyhow::Result;
use serde::Deserialize;

use super::{Poll, Provider};
use crate::model::{Category, Kind, Reading};
use crate::util::now_ms;

#[derive(Deserialize)]
struct Pushed {
    id: String,
    device: String,
    name: String,
    category: Category,
    kind: Kind,
    value: f64,
    #[serde(default)]
    limit: Option<f64>,
}

static LATEST: Mutex<(u64, Vec<Reading>)> = Mutex::new((0, Vec::new()));
/// Readings older than this are not shown as current.
const STALE_MS: u64 = 10_000;

/// Replace the pushed readings with a JSON array of new ones.
pub fn push(json: &str) -> Result<()> {
    let pushed: Vec<Pushed> = serde_json::from_str(json)?;
    let readings = pushed
        .into_iter()
        .map(|p| Reading::new(p.id, p.device, p.name, p.category, p.kind, p.value).limit(p.limit))
        .collect();
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = (now_ms(), readings);
    Ok(())
}

pub struct External;

impl Provider for External {
    fn poll(&mut self, out: &mut Poll) {
        let latest = LATEST.lock().unwrap_or_else(|e| e.into_inner());
        if now_ms().saturating_sub(latest.0) < STALE_MS {
            out.readings.extend(latest.1.iter().cloned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushed_readings_come_out_of_the_next_poll() {
        push(r#"[{"id":"battery/t","device":"Battery","name":"Temperature","category":"battery","kind":"temperature","value":31.5}]"#).unwrap();
        let mut p = Poll::default();
        External.poll(&mut p);
        assert_eq!(p.readings[0].value, 31.5);
        assert!(push("[{}]").is_err());
    }
}
