//! Threshold alerts. A rule must hold for a while before it fires, and must be
//! clear for just as long before it resets, so a value hovering at the
//! threshold does not flap.

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::model::{Category, Kind, Reading, format_value};
use crate::util::glob;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Above,
    Below,
    /// The sensor stopped reporting; the threshold does not matter.
    Missing,
    /// A count grew beyond the highest one reported so far.
    Rises,
    /// A fan that was turning stands still although its device is warm.
    Stalls,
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
    #[serde(default)]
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
            Op::Missing | Op::Rises | Op::Stalls => false,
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

/// Bring saved rules up to date. Three of the usual ones once left out other PCs,
/// whose sensors begin with `remote/<name>/`. Rules that were changed stay as they are.
pub fn renew(rules: &mut [Rule]) {
    let usual = default_rules();
    for r in rules {
        let wide = format!("*{}", r.sensor);
        if usual.iter().any(|u| *u == Rule { sensor: wide.clone(), enabled: u.enabled, ..r.clone() }) {
            r.sensor = wide;
        }
    }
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
        fault("The processor reported a hardware fault", "*errors/mce"),
        fault("The memory has errors", "*errors/edac-uncorrected"),
        rule("CPU is very hot", Category::Cpu, Kind::Temperature, Op::Above, 95.0, 10),
        rule("GPU is very hot", Category::Gpu, Kind::Temperature, Op::Above, 88.0, 10),
        rule("Drive is hot", Category::Storage, Kind::Temperature, Op::Above, 70.0, 30),
        // Fill levels only: wear and spare blocks are levels too.
        Rule {
            sensor: "*disk*/used-percent".into(),
            ..rule("Disk is almost full", Category::Storage, Kind::Level, Op::Above, 95.0, 0)
        },
        fault("A drive predicts its own failure", "*smart*/failing"),
        fault("A drive reports a critical condition", "*smart*/warnings"),
        Rule { op: Op::Rises, ..fault("A drive has new errors", "*smart*/errors") },
        Rule {
            op: Op::Below,
            threshold: 1.0,
            hold_secs: 60,
            ..fault("Another PC stopped answering", "remote/*/online")
        },
        fault("Possible malware or break-in", "*security/serious/*"),
        Rule {
            kind: Some(Kind::Fan),
            op: Op::Stalls,
            hold_secs: 60,
            ..fault("A fan stands still while it is hot", "*")
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// The programs that used the processor most when it happened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub busiest: Vec<String>,
}

impl Event {
    /// One sentence for people.
    pub fn describe(&self) -> String {
        let value = format_value(self.kind, self.value);
        let mut text = match (self.op, self.raised) {
            (Op::Rises, _) if self.threshold > 0.0 => {
                format!("{} grew from {} to {value}", self.label, format_value(self.kind, self.threshold))
            }
            (Op::Stalls, true) => format!("{} stands still although it is hot", self.label),
            (Op::Stalls, false) => format!("{} is no longer standing still in the heat ({value})", self.label),
            (Op::Missing, true) => format!("{} stopped reporting; it was at {value}", self.label),
            (Op::Missing, false) => format!("{} reports again, at {value}", self.label),
            (_, true) => format!("{} is at {value}", self.label),
            (_, false) => format!("{} is back at {value}", self.label),
        };
        if self.raised && !self.busiest.is_empty() {
            text += &format!(". Busiest programs: {}", self.busiest.join(", "));
        }
        text
    }
}

fn raise(now: u64, rule: &Rule, r: &Reading, raised: bool) -> Event {
    Event {
        time: now,
        rule: rule.name.clone(),
        sensor: r.id.clone(),
        label: format!("{} · {}", r.device, r.name),
        kind: r.kind,
        value: r.value,
        threshold: rule.threshold,
        op: rule.op,
        raised,
        busiest: Vec::new(),
    }
}

#[derive(Default)]
struct State {
    /// When the condition last flipped away from the current state.
    changing_since: Option<u64>,
    /// Since when the sensor has been silent.
    absent_since: Option<u64>,
    active: Option<Event>,
}

pub struct Engine {
    rules: Vec<Rule>,
    states: HashMap<(usize, String), State>,
    /// Last readings of the sensors that a "missing" rule watches.
    seen: HashMap<(usize, String), Reading>,
    /// Highest counts reported, by rule name and sensor.
    peaks: HashMap<(String, String), f64>,
    /// Fans that have been seen turning.
    turned: HashSet<String>,
    events: VecDeque<Event>,
}

/// Whether the device of a fan is warm enough that the fan should turn.
fn is_warm(fan: &Reading, all: &[Reading]) -> bool {
    let hottest = |own: &dyn Fn(&Reading) -> bool| {
        let heat = all.iter().filter(|r| r.kind == Kind::Temperature && own(r));
        heat.map(|r| r.value).max_by(f64::total_cmp)
    };
    // The same PC, for sensors that came from another one.
    let home = |id: &str| id.strip_prefix("remote/").map(|r| r.split('/').next().unwrap_or("").to_string());
    match fan.category {
        Category::Gpu => hottest(&|r| r.device == fan.device).is_some_and(|t| t >= 65.0),
        _ => hottest(&|r| r.category == Category::Cpu && home(&r.id) == home(&fan.id)).is_some_and(|t| t >= 70.0),
    }
}

impl Engine {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self {
            rules,
            states: HashMap::new(),
            seen: HashMap::new(),
            peaks: HashMap::new(),
            turned: HashSet::new(),
            events: VecDeque::new(),
        }
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn set_rules(&mut self, rules: Vec<Rule>) {
        // What an unchanged rule has already reported stays reported.
        let old = std::mem::replace(&mut self.rules, rules);
        let place = |i: usize| self.rules.iter().position(|r| old.get(i) == Some(r));
        let states = std::mem::take(&mut self.states);
        self.states = states.into_iter().filter_map(|((i, id), s)| Some(((place(i)?, id), s))).collect();
        let seen = std::mem::take(&mut self.seen);
        self.seen = seen.into_iter().filter_map(|((i, id), r)| Some(((place(i)?, id), r))).collect();
    }

    /// Bring back what happened before a restart.
    pub fn restore(&mut self, events: impl IntoIterator<Item = Event>) {
        let mut open: HashMap<(String, String), Event> = HashMap::new();
        for e in events {
            let key = (e.rule.clone(), e.sensor.clone());
            match (e.op, e.raised) {
                (Op::Rises, _) => {
                    let peak = self.peaks.entry(key).or_insert(0.0);
                    *peak = peak.max(e.value);
                }
                // Whether such a sensor is back shows without help.
                (Op::Missing, _) => {}
                (_, true) => drop(open.insert(key, e.clone())),
                (_, false) => drop(open.remove(&key)),
            }
            self.events.push_back(e);
        }
        // An alert that is still up must not be announced again.
        for e in open.into_values() {
            if let Some(i) = self.rules.iter().position(|r| r.enabled && r.name == e.rule && r.op == e.op) {
                self.states.insert((i, e.sensor.clone()), State { active: Some(e), ..Default::default() });
            }
        }
        while self.events.len() > 200 {
            self.events.pop_front();
        }
    }

    pub fn active(&self) -> Vec<Event> {
        let mut active: Vec<_> = self.states.values().filter_map(|s| s.active.clone()).collect();
        active.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.label.cmp(&b.label)));
        active
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.iter().rev().cloned().collect()
    }

    /// Add the programs that were busy to an event just raised.
    pub fn explain(&mut self, event: &Event) {
        let same = |e: &&mut Event| e.time == event.time && e.sensor == event.sensor && e.rule == event.rule;
        let active = self.states.values_mut().filter_map(|s| s.active.as_mut());
        for e in self.events.iter_mut().chain(active).filter(same) {
            e.busiest = event.busiest.clone();
        }
    }

    /// Feed one poll; returns the alerts raised or cleared by it.
    pub fn evaluate(&mut self, now: u64, readings: &[Reading]) -> Vec<Event> {
        let mut fired = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            let mut checks: Vec<(Reading, bool)> = Vec::new();
            for r in readings.iter().filter(|r| rule.matches(r)) {
                if rule.op == Op::Rises {
                    let peak = self.peaks.entry((rule.name.clone(), r.id.clone())).or_insert(0.0);
                    if r.value > *peak {
                        // Growth is an event, not a state that could end.
                        fired.push(Event { threshold: *peak, ..raise(now, rule, r, true) });
                        *peak = r.value;
                    }
                    continue;
                }
                if rule.op == Op::Stalls {
                    if r.value > 0.0 {
                        self.turned.insert(r.id.clone());
                    }
                    checks.push((r.clone(), r.value <= 0.0 && self.turned.contains(&r.id) && is_warm(r, readings)));
                    continue;
                }
                checks.push((r.clone(), rule.breached(r.value)));
                // Sleeping drives are left alone, so they are silent on purpose.
                if rule.op == Op::Missing && !r.id.starts_with("smart/") {
                    self.seen.insert((index, r.id.clone()), r.clone());
                }
            }
            if rule.op == Op::Missing && rule.enabled {
                let gone = self.seen.iter().filter(|((i, id), _)| *i == index && !readings.iter().any(|r| r.id == *id));
                checks.extend(gone.map(|(_, r)| (r.clone(), true)));
            }
            // An alert on a sensor that is gone for good must not stay up for ever.
            let mut ended = Vec::new();
            self.states.retain(|(i, id), state| {
                if *i != index || rule.op == Op::Missing || readings.iter().any(|r| r.id == *id) {
                    state.absent_since = None;
                    return true;
                }
                let stays = now.saturating_sub(*state.absent_since.get_or_insert(now)) < 300_000;
                if !stays {
                    // Written down, or the next start would bring it back.
                    ended.extend(state.active.take().map(|e| Event { time: now, raised: false, ..e }));
                }
                stays
            });
            fired.extend(ended);
            for (r, breached) in &checks {
                let state = self.states.entry((index, r.id.clone())).or_default();
                let breached = *breached;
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
                let event = raise(now, rule, r, breached);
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
    fn notices_a_sensor_that_goes_away() {
        let rule = Rule { op: Op::Missing, hold_secs: 5, sensor: "cpu/t".into(), ..default_rules()[2].clone() };
        let mut e = Engine::new(vec![rule]);
        assert!(e.evaluate(0, &[]).is_empty() && e.evaluate(9_000, &[]).is_empty(), "never seen, never missed");
        assert!(e.evaluate(10_000, &temp(50.0)).is_empty());
        assert!(e.evaluate(11_000, &[]).is_empty());
        let raised = e.evaluate(16_000, &[]);
        assert_eq!(raised[0].describe(), "CPU · Package stopped reporting; it was at 50.0 °C");
        e.evaluate(17_000, &temp(51.0));
        assert_eq!(e.evaluate(22_000, &temp(52.0))[0].describe(), "CPU · Package reports again, at 52.0 °C");
    }

    #[test]
    fn growing_errors_are_reported_once_even_after_a_restart() {
        let bad = |v| vec![Reading::new("smart/1a/errors", "Disk", "Errors", Category::Storage, Kind::Count, v)];
        let mut e = Engine::new(default_rules());
        assert!(e.evaluate(0, &bad(0.0)).is_empty());
        let first = e.evaluate(1, &bad(3.0));
        assert_eq!(first[0].describe(), "Disk · Errors is at 3");
        assert!(e.evaluate(2, &bad(3.0)).is_empty() && e.active().is_empty());
        let more = e.evaluate(3, &bad(5.0));
        assert_eq!(more[0].describe(), "Disk · Errors grew from 3 to 5");
        let mut again = Engine::new(default_rules());
        again.restore(first.into_iter().chain(more));
        assert!(again.evaluate(4, &bad(5.0)).is_empty());
        assert_eq!(again.evaluate(5, &bad(6.0)).len(), 1);
    }

    #[test]
    fn an_alert_that_is_still_up_is_not_announced_again() {
        let rule = Rule { hold_secs: 0, ..default_rules()[2].clone() };
        let mut e = Engine::new(vec![rule.clone()]);
        let raised = e.evaluate(0, &temp(99.0));
        let mut again = Engine::new(vec![rule.clone()]);
        again.restore(raised);
        assert!(again.evaluate(1, &temp(99.0)).is_empty() && again.active().len() == 1);
        // Another rule was added in front of it.
        again.set_rules(vec![default_rules()[0].clone(), rule]);
        assert!(again.evaluate(2, &temp(99.0)).is_empty() && again.active().len() == 1);
        assert!(!again.evaluate(3, &temp(50.0))[0].raised);
    }

    #[test]
    fn only_a_fan_that_should_turn_raises_an_alert() {
        let at = |rpm, heat| {
            let mut list = temp(heat);
            list.push(Reading::new("hwmon/x/fan1", "Board", "Fan 1", Category::Board, Kind::Fan, rpm));
            list
        };
        let mut e = Engine::new(default_rules());
        assert!(
            e.evaluate(0, &at(0.0, 80.0)).is_empty() && e.evaluate(90_000, &at(0.0, 80.0)).is_empty(),
            "empty header"
        );
        e.evaluate(100_000, &at(900.0, 80.0));
        assert!(
            e.evaluate(110_000, &at(0.0, 45.0)).is_empty() && e.evaluate(200_000, &at(0.0, 45.0)).is_empty(),
            "cool"
        );
        assert!(e.evaluate(210_000, &at(0.0, 80.0)).is_empty());
        let raised = e.evaluate(270_000, &at(0.0, 80.0));
        assert_eq!(raised[0].describe(), "Board · Fan 1 stands still although it is hot");
    }

    #[test]
    fn alerts_do_not_outlive_their_sensor() {
        let mut e = Engine::new(vec![Rule { hold_secs: 0, ..default_rules()[2].clone() }]);
        assert_eq!(e.evaluate(0, &temp(99.0)).len(), 1);
        e.evaluate(1000, &[]);
        assert_eq!(e.active().len(), 1);
        e.evaluate(302_000, &[]);
        assert!(e.active().is_empty());
    }

    #[test]
    fn a_healthy_nvme_drive_is_not_full() {
        let mut e = Engine::new(default_rules());
        let level = |id: &str, v| Reading::new(id, "D", "L", Category::Storage, Kind::Level, v);
        assert!(e.evaluate(0, &[level("smart/1a/spare", 100.0)]).is_empty());
        assert_eq!(e.evaluate(1, &[level("disk/home/used-percent", 97.0)]).len(), 1);
        assert_eq!(e.evaluate(2, &[level("remote/nas/disk/used-percent", 97.0)]).len(), 1);
    }

    const FAULTS: [&str; 3] = ["errors/mce", "errors/edac-uncorrected", "security/serious/miner"];

    fn count(id: &str, value: f64) -> Reading {
        Reading::new(id, "D", "N", Category::Board, Kind::Count, value)
    }

    #[test]
    fn faults_of_other_pcs_raise_the_usual_alerts() {
        for id in FAULTS {
            for id in [id.to_string(), format!("remote/nas/{id}")] {
                let mut e = Engine::new(default_rules());
                assert!(e.evaluate(0, &[count(&id, 0.0)]).is_empty(), "{id}");
                assert_eq!(e.evaluate(1000, &[count(&id, 1.0)]).len(), 1, "{id}");
            }
        }
        let mut e = Engine::new(default_rules());
        let others = ["errors/edac-corrected", "remote/nas/errors/edac-corrected", "remote/nas/security/notes/miner"];
        assert!(e.evaluate(0, &others.map(|id| count(id, 5.0))).is_empty());
    }

    #[test]
    fn saved_rules_learn_about_other_pcs_unless_changed() {
        let narrow = |mut r: Rule| {
            r.sensor = r.sensor.trim_start_matches('*').into();
            r
        };
        let usual: Vec<Rule> = default_rules()
            .into_iter()
            .filter(|r| r.sensor != "*" && FAULTS.iter().any(|id| glob(&r.sensor, id)))
            .collect();
        assert_eq!(usual.len(), 3);
        let mut old: Vec<Rule> = usual.iter().cloned().map(narrow).collect();
        old[1].enabled = false;
        renew(&mut old);
        assert!(old.iter().zip(&usual).all(|(o, u)| o.sensor == u.sensor));
        assert!(!old[1].enabled, "what was switched off stays off");

        let own = Rule { threshold: 5.0, ..narrow(usual[0].clone()) };
        let named = Rule { name: "Mine".into(), ..narrow(usual[0].clone()) };
        let mut kept = vec![own, named];
        kept.extend(default_rules());
        let before = kept.clone();
        renew(&mut kept);
        assert_eq!(kept, before);
    }

    #[test]
    fn rules_only_match_their_kind() {
        let mut e = Engine::new(default_rules());
        let load = [Reading::new("cpu/load", "CPU", "Load", Category::Cpu, Kind::Load, 100.0)];
        assert!(e.evaluate(0, &load).is_empty() && e.evaluate(99_000, &load).is_empty());
    }
}
