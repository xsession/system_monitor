//! The user's own view of the sensors: names, corrections, hidden ones, and
//! sensors calculated from others.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::model::{Category, Kind, Reading};
use crate::util::glob;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Adjust {
    pub name: Option<String>,
    pub hidden: bool,
    /// shown = measured × scale + offset
    pub scale: Option<f64>,
    pub offset: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Sum,
    Average,
    Highest,
    Lowest,
    /// The first sensor minus all others.
    Difference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub name: String,
    pub op: Op,
    /// Sensor ids; `*` matches anything.
    pub sensors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    pub adjust: BTreeMap<String, Adjust>,
    pub custom: Vec<Custom>,
}

impl Tuning {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.adjust.len() <= 5000 && self.custom.len() <= 100, "too many sensor settings");
        for (id, a) in &self.adjust {
            ensure!(a.name.as_ref().is_none_or(|n| !n.trim().is_empty() && n.len() <= 200), "{id} needs a name");
            let numbers = [a.scale, a.offset];
            ensure!(numbers.iter().flatten().all(|v| v.is_finite()), "{id} needs plain numbers");
        }
        for (i, c) in self.custom.iter().enumerate() {
            ensure!(!c.name.trim().is_empty() && c.name.len() <= 200, "a calculated sensor needs a name");
            ensure!(!c.sensors.is_empty() && c.sensors.len() <= 100, "\"{}\" needs at least one sensor", c.name);
            ensure!(self.custom[..i].iter().all(|o| o.name != c.name), "there are two sensors named \"{}\"", c.name);
        }
        Ok(())
    }

    pub fn hidden(&self, id: &str) -> bool {
        self.adjust.get(id).is_some_and(|a| a.hidden)
    }

    pub fn apply(&self, readings: &mut Vec<Reading>) {
        for r in readings.iter_mut() {
            let Some(a) = self.adjust.get(&r.id) else { continue };
            if let Some(name) = &a.name {
                r.name.clone_from(name);
            }
            r.value = r.value * a.scale.unwrap_or(1.0) + a.offset.unwrap_or(0.0);
        }
        let calculated: Vec<_> = self.custom.iter().filter_map(|c| c.read(readings)).collect();
        readings.extend(calculated);
    }
}

impl Custom {
    fn read(&self, all: &[Reading]) -> Option<Reading> {
        let mut parts: Vec<&Reading> = Vec::new();
        for pattern in &self.sensors {
            for r in all.iter().filter(|r| *pattern == r.id || glob(pattern, &r.id)) {
                // Adding degrees to watts means nothing; the first sensor decides.
                if parts.first().is_none_or(|f| f.kind == r.kind) && parts.iter().all(|p| p.id != r.id) {
                    parts.push(r);
                }
            }
        }
        let values = || parts.iter().map(|r| r.value);
        let first = parts.first()?;
        let value = match self.op {
            Op::Sum => values().sum(),
            Op::Average => values().sum::<f64>() / parts.len() as f64,
            Op::Highest => values().max_by(f64::total_cmp)?,
            Op::Lowest => values().min_by(f64::total_cmp)?,
            Op::Difference => first.value - values().skip(1).sum::<f64>(),
        };
        let (category, kind): (Category, Kind) = (first.category, first.kind);
        Some(Reading::new(format!("custom/{}", self.name), "Calculated", self.name.clone(), category, kind, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_corrects_and_calculates() {
        let t: Tuning = serde_json::from_str(
            r#"{"adjust":{"a":{"name":"Water","offset":-2},"b":{"hidden":true}},
                "custom":[{"name":"Rise","op":"difference","sensors":["a","b"]},
                          {"name":"Top","op":"highest","sensors":["*"]},
                          {"name":"None","op":"sum","sensors":["missing"]}]}"#,
        )
        .unwrap();
        t.validate().unwrap();
        let r = |id: &str, kind, v| Reading::new(id, "D", id, Category::Board, kind, v);
        let mut list =
            vec![r("a", Kind::Temperature, 42.0), r("b", Kind::Temperature, 25.0), r("fan", Kind::Fan, 900.0)];
        t.apply(&mut list);
        let got: Vec<_> = list.iter().map(|r| (r.name.as_str(), r.value)).collect();
        assert_eq!(got, [("Water", 40.0), ("b", 25.0), ("fan", 900.0), ("Rise", 15.0), ("Top", 40.0)]);
        assert!(t.hidden("b") && !t.hidden("a"));
    }
}
