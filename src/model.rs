//! The vocabulary every other module speaks: what a sensor reading is.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Cpu,
    Gpu,
    Memory,
    Storage,
    Network,
    Battery,
    Board,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Temperature,
    Voltage,
    Current,
    Power,
    Energy,
    Fan,
    Clock,
    /// How busy something is, in percent.
    Load,
    /// How full something is, or any other ratio, in percent.
    Level,
    Data,
    Throughput,
    Duration,
    Count,
}

impl Kind {
    pub fn unit(self) -> &'static str {
        match self {
            Kind::Temperature => "°C",
            Kind::Voltage => "V",
            Kind::Current => "A",
            Kind::Power => "W",
            Kind::Energy => "Wh",
            Kind::Fan => "RPM",
            Kind::Clock => "MHz",
            Kind::Load | Kind::Level => "%",
            Kind::Data => "B",
            Kind::Throughput => "B/s",
            Kind::Duration => "s",
            Kind::Count => "",
        }
    }
}

/// One value reported by a provider during one poll.
#[derive(Debug, Clone, Serialize)]
pub struct Reading {
    /// Stable across restarts, so alerts and logs can refer to it.
    pub id: String,
    pub device: String,
    pub name: String,
    pub category: Category,
    pub kind: Kind,
    pub value: f64,
    /// The limit the hardware itself declares (critical temperature, power cap).
    pub limit: Option<f64>,
}

impl Reading {
    pub fn new(
        id: impl Into<String>,
        device: impl Into<String>,
        name: impl Into<String>,
        category: Category,
        kind: Kind,
        value: f64,
    ) -> Self {
        Self { id: id.into(), device: device.into(), name: name.into(), category, kind, value, limit: None }
    }

    pub fn limit(mut self, limit: Option<f64>) -> Self {
        self.limit = limit;
        self
    }
}

/// Render a value the way a person reads it.
pub fn format_value(kind: Kind, value: f64) -> String {
    match kind {
        Kind::Data | Kind::Throughput => {
            let mut v = value;
            let mut unit = "B";
            for next in ["KiB", "MiB", "GiB", "TiB"] {
                if v.abs() < 1024.0 {
                    break;
                }
                v /= 1024.0;
                unit = next;
            }
            let suffix = if kind == Kind::Throughput { "/s" } else { "" };
            let digits = if unit == "B" { 0 } else { 1 };
            format!("{v:.digits$} {unit}{suffix}")
        }
        Kind::Duration => {
            let s = value.max(0.0) as u64;
            match s {
                0..=59 => format!("{s} s"),
                60..=3599 => format!("{} min", s / 60),
                3600..=172_799 => format!("{} h {} min", s / 3600, s % 3600 / 60),
                _ => format!("{} d {} h", s / 86_400, s % 86_400 / 3600),
            }
        }
        Kind::Voltage | Kind::Current => format!("{value:.3} {}", kind.unit()),
        Kind::Fan | Kind::Clock => format!("{value:.0} {}", kind.unit()),
        Kind::Count => format!("{value:.0}"),
        _ => format!("{value:.1} {}", kind.unit()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_for_people() {
        assert_eq!(format_value(Kind::Data, 512.0), "512 B");
        assert_eq!(format_value(Kind::Throughput, 1536.0), "1.5 KiB/s");
        assert_eq!(format_value(Kind::Temperature, 45.25), "45.2 °C");
        assert_eq!(format_value(Kind::Duration, 3700.0), "1 h 1 min");
        assert_eq!(format_value(Kind::Count, 3.0), "3");
    }
}
