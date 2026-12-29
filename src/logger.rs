//! CSV logging. Columns are fixed when logging starts, so every row lines up;
//! a sensor that disappears leaves its cell empty.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::model::Reading;

pub struct CsvLog {
    path: PathBuf,
    out: BufWriter<File>,
    columns: Vec<String>,
    pub rows: u64,
}

fn quote(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_string() }
}

impl CsvLog {
    pub fn create(path: &Path, readings: &[Reading]) -> Result<Self> {
        Self::with(path, readings, &[])
    }

    /// With the given columns in their order, also those of sensors that are not there now.
    pub fn with(path: &Path, readings: &[Reading], ids: &[String]) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        }
        // Never overwrite an earlier log.
        let file = File::create_new(path).with_context(|| format!("could not create {}", path.display()))?;
        let mut out = BufWriter::new(file);
        write!(out, "Time")?;
        let all: Vec<String> =
            if ids.is_empty() { readings.iter().map(|r| r.id.clone()).collect() } else { ids.to_vec() };
        for id in &all {
            let Some(r) = readings.iter().find(|r| r.id == *id) else {
                write!(out, ",{}", quote(id))?;
                continue;
            };
            let unit = r.kind.unit();
            let unit = if unit.is_empty() { String::new() } else { format!(" [{unit}]") };
            write!(out, ",{}", quote(&format!("{} / {}{unit}", r.device, r.name)))?;
        }
        writeln!(out)?;
        out.flush()?;
        Ok(Self { path: path.into(), out, columns: all, rows: 0 })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&mut self, time_ms: u64, readings: &[Reading]) -> Result<()> {
        let values: HashMap<&str, f64> = readings.iter().map(|r| (r.id.as_str(), r.value)).collect();
        let time = chrono::DateTime::from_timestamp_millis(time_ms as i64).unwrap_or_default();
        write!(self.out, "{}", time.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S%.3f%:z"))?;
        for id in &self.columns {
            match values.get(id.as_str()) {
                Some(v) => write!(self.out, ",{}", (v * 1000.0).round() / 1000.0)?,
                None => write!(self.out, ",")?,
            }
        }
        writeln!(self.out)?;
        self.out.flush()?;
        self.rows += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Kind};

    #[test]
    fn rows_line_up_even_when_a_sensor_vanishes() {
        let dir = std::env::temp_dir().join(format!("system-monitor-log-{}", std::process::id()));
        let path = dir.join("log.csv");
        let a = Reading::new("a", "CPU, main", "Temp", Category::Cpu, Kind::Temperature, 50.0);
        let b = Reading::new("b", "Fan", "Speed", Category::Board, Kind::Fan, 900.0);
        let mut log = CsvLog::create(&path, &[a.clone(), b.clone()]).unwrap();
        log.append(0, &[b.clone(), a]).unwrap();
        log.append(1000, &[b]).unwrap();
        assert!(CsvLog::create(&path, &[]).is_err(), "must not overwrite");
        let own = dir.join("own.csv");
        let c = Reading::new("c", "C", "Load", Category::Cpu, Kind::Load, 7.0);
        CsvLog::with(&own, std::slice::from_ref(&c), &["gone".into(), "c".into()])
            .unwrap()
            .append(0, std::slice::from_ref(&c))
            .unwrap();
        let own = std::fs::read_to_string(own).unwrap();
        assert!(own.starts_with("Time,gone,C / Load [%]\n") && own.ends_with(",,7\n"), "{own}");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines[0], "Time,\"CPU, main / Temp [°C]\",Fan / Speed [RPM]");
        assert!(lines[1].ends_with(",50,900"));
        assert!(lines[2].ends_with(",,900"));
    }
}
