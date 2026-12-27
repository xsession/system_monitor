//! Threshold alerts. A rule must hold for a while before it fires, and must be
//! clear for just as long before it resets, so a value hovering at the
//! threshold does not flap.

use std::collections::{HashMap, VecDeque};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::model::{Category, Kind, Reading};
use crate::util::glob;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Above,
    Below,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    /// Sensor id; `*` matches anything.
    pub sensor: String,
    #[serde(default)]
    pub category: Option<Category>,
    #[serde(default)]
    pub kind: Option<Kind>,
    pub op: Op,
    pub threshold: f64,
    #[serde(default)]
    pub hold_secs: u64,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Rule {
    fn matches(&self, r: &Reading) -> bool {
        self.enabled
            && self.category.is_none_or(|c| c == r.category)
            && self.kind.is_none_or(|k| k == r.kind)
            && (self.sensor == r.id || glob(&self.sensor, &r.id))
    }

    fn breached(&self, value: f64) -> bool {
        match self.op {
            Op::Above => value > self.threshold,
            Op::Below => value < self.threshold,
        }
    }
}

pub fn validate(rules: &[Rule]) -> Result<()> {
    ensure!(rules.len() <= 200, "too many rules");
    for r in rules {
        ensure!(!r.name.trim().is_empty() && r.name.len() <= 200, "a rule needs a name");
        ensure!(!r.sensor.is_empty() && r.sensor.len() <= 300, "rule \"{}\" needs a sensor", r.name);
        ensure!(r.threshold.is_finite(), "rule \"{}\" needs a numeric threshold", r.name);
        ensure!(r.hold_secs <= 86_400, "rule \"{}\" waits longer than a day", r.name);
    }
    Ok(())
}

pub fn default_rules() -> Vec<Rule> {
    let rule = |name: &str, category, kind, op, threshold, hold_secs| Rule {
        name: name.into(),
        sensor: "*".into(),
        category: Some(category),
        kind: Some(kind),
        op,
        threshold,
        hold_secs,
        enabled: true,
    };
    let fault = |name: &str, sensor: &str| Rule {
        name: name.into(),
        sensor: sensor.into(),
        category: None,
        kind: None,
        op: Op::Above,
        threshold: 0.0,
        hold_secs: 0,
        enabled: true,
    };
    vec![
        fault("The processor reported a hardware fault", "errors/mce"),
        fault("The memory has errors", "errors/edac-uncorrected"),
        rule("CPU is very hot", Category::Cpu, Kind::Temperature, Op::Above, 95.0, 10),
        rule("GPU is very hot", Category::Gpu, Kind::Temperature, Op::Above, 88.0, 10),
        rule("Drive is hot", Category::Storage, Kind::Temperature, Op::Above, 70.0, 30),
        rule("Disk is almost full", Category::Storage, Kind::Level, Op::Above, 95.0, 0),
    ]
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub time: u64,
    pub rule: String,
    pub sensor: String,
    pub label: String,
    pub kind: Kind,
    pub value: f64,
    pub threshold: f64,
    pub op: Op,
    /// true when the alert was raised, false when it cleared.
    pub raised: bool,
}

#[derive(Default)]
struct State {
    /// When the condition last flipped away from the current state.
    changing_since: Option<u64>,
    active: Option<Event>,
}

pub struct Engine {
    rules: Vec<Rule>,
    states: HashMap<(usize, String), State>,
    events: VecDeque<Event>,
}

impl Engine {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self { rules, states: HashMap::new(), events: VecDeque::new() }
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn set_rules(&mut self, rules: Vec<Rule>) {
        self.rules = rules;
        self.states.clear();
    }

    pub fn active(&self) -> Vec<Event> {
        let mut active: Vec<_> = self.states.values().filter_map(|s| s.active.clone()).collect();
        active.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.label.cmp(&b.label)));
        active
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.iter().rev().cloned().collect()
    }

    /// Feed one poll; returns the alerts raised or cleared by it.
    pub fn evaluate(&mut self, now: u64, readings: &[Reading]) -> Vec<Event> {
        let mut fired = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            for r in readings.iter().filter(|r| rule.matches(r)) {
                let state = self.states.entry((index, r.id.clone())).or_default();
                let breached = rule.breached(r.value);
                if breached == state.active.is_some() {
                    state.changing_since = None;
                    if let Some(active) = &mut state.active {
                        active.value = r.value;
                    }
                    continue;
                }
                let since = *state.changing_since.get_or_insert(now);
                if now.saturating_sub(since) < rule.hold_secs * 1000 {
                    continue;
                }
                state.changing_since = None;
                let event = Event {
                    time: now,
                    rule: rule.name.clone(),
                    sensor: r.id.clone(),
                    label: format!("{} · {}", r.device, r.name),
                    kind: r.kind,
                    value: r.value,
                    threshold: rule.threshold,
                    op: rule.op,
                    raised: breached,
                };
                state.active = breached.then(|| event.clone());
                fired.push(event);
            }
        }
        for e in &fired {
            self.events.push_back(e.clone());
            if self.events.len() > 200 {
                self.events.pop_front();
            }
        }
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(v: f64) -> Vec<Reading> {
        vec![Reading::new("cpu/t", "CPU", "Package", Category::Cpu, Kind::Temperature, v)]
    }

    #[test]
    fn holds_before_raising_and_before_clearing() {
        let mut rules = default_rules();
        rules.retain(|r| r.category == Some(Category::Cpu));
        let mut e = Engine::new(rules);
        assert!(e.evaluate(0, &temp(99.0)).is_empty());
        assert!(e.evaluate(5_000, &temp(99.0)).is_empty());
        // A dip restarts the clock.
        assert!(e.evaluate(6_000, &temp(80.0)).is_empty());
        assert!(e.evaluate(7_000, &temp(99.0)).is_empty());
        assert!(e.evaluate(16_000, &temp(99.0)).is_empty());
        let raised = e.evaluate(17_000, &temp(99.0));
        assert!(raised.len() == 1 && raised[0].raised);
        assert_eq!(e.active().len(), 1);
        assert!(e.evaluate(18_000, &temp(80.0)).is_empty());
        let cleared = e.evaluate(28_000, &temp(80.0));
        assert!(cleared.len() == 1 && !cleared[0].raised);
        assert!(e.active().is_empty());
        assert_eq!(e.events().len(), 2);
    }

    #[test]
    fn rules_only_match_their_kind() {
        let mut e = Engine::new(default_rules());
        let load = [Reading::new("cpu/load", "CPU", "Load", Category::Cpu, Kind::Load, 100.0)];
        assert!(e.evaluate(0, &load).is_empty() && e.evaluate(99_000, &load).is_empty());
    }
}
