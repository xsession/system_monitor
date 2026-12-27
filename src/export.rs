//! One table, many file formats: measured history and benchmark comparisons.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::hub::{Hub, SensorView};
use crate::model::Kind;
use crate::stress::Report;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Comma-separated values
    Csv,
    /// Tab-separated values
    Tsv,
    /// One JSON document
    Json,
    /// JSON Lines: one object per row
    Jsonl,
    /// Excel workbook
    Xlsx,
    /// Markdown table
    Md,
    /// Web page, ready to print
    Html,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Jsonl => "jsonl",
            Self::Xlsx => "xlsx",
            Self::Md => "md",
            Self::Html => "html",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Csv => "text/csv; charset=utf-8",
            Self::Tsv => "text/tab-separated-values; charset=utf-8",
            Self::Json => "application/json",
            Self::Jsonl => "application/x-ndjson",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::Md => "text/markdown; charset=utf-8",
            Self::Html => "text/html; charset=utf-8",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    /// Milliseconds since 1970.
    Time(u64),
}

pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

pub fn local(ms: u64) -> chrono::DateTime<chrono::Local> {
    chrono::DateTime::from_timestamp_millis(ms as i64).unwrap_or_default().with_timezone(&chrono::Local)
}

/// Shortest text that keeps the precision the sensors have.
fn number(v: f64) -> String {
    let digits = if v.abs() >= 1000.0 { 1 } else { 4 };
    let s = format!("{v:.digits$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

pub(crate) fn text(cell: &Cell) -> String {
    match cell {
        Cell::Empty => String::new(),
        Cell::Text(t) => t.clone(),
        Cell::Number(n) => number(*n),
        Cell::Time(ms) => local(*ms).format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string(),
    }
}

impl Table {
    pub fn write(&self, format: Format) -> Result<Vec<u8>> {
        Ok(match format {
            Format::Csv => self.lines(",", |t| {
                if t.contains([',', '"', '\n', '\r']) { format!("\"{}\"", t.replace('"', "\"\"")) } else { t }
            }),
            Format::Tsv => self.lines("\t", |t| t.replace(['\t', '\n', '\r'], " ")),
            Format::Md => {
                let clean = |t: String| t.replace('|', "\\|").replace(['\n', '\r'], " ");
                let row = |cells: Vec<String>| format!("| {} |\n", cells.join(" | "));
                let mut out = row(self.columns.iter().cloned().map(clean).collect());
                out.push_str(&row(vec!["---".into(); self.columns.len()]));
                for r in &self.rows {
                    out.push_str(&row(r.iter().map(text).map(clean).collect()));
                }
                out.into_bytes()
            }
            Format::Json => serde_json::to_vec_pretty(&self.objects())?,
            Format::Jsonl => {
                let mut out = Vec::new();
                for o in self.objects() {
                    serde_json::to_writer(&mut out, &o)?;
                    out.push(b'\n');
                }
                out
            }
            Format::Xlsx => self.xlsx()?,
            Format::Html => crate::report::page("System Monitor", &crate::report::table(self)).into_bytes(),
        })
    }

    fn lines(&self, separator: &str, quote: impl Fn(String) -> String) -> Vec<u8> {
        let mut out = self.columns.iter().cloned().map(&quote).collect::<Vec<_>>().join(separator);
        out.push('\n');
        for r in &self.rows {
            out.push_str(&r.iter().map(text).map(&quote).collect::<Vec<_>>().join(separator));
            out.push('\n');
        }
        out.into_bytes()
    }

    fn objects(&self) -> Vec<Value> {
        let value = |c: &Cell| match c {
            Cell::Empty => Value::Null,
            Cell::Number(n) => json!(n),
            c => json!(text(c)),
        };
        let object =
            |r: &Vec<Cell>| Value::Object(self.columns.iter().cloned().zip(r.iter().map(value)).collect::<Map<_, _>>());
        self.rows.iter().map(object).collect()
    }

    fn xlsx(&self) -> Result<Vec<u8>> {
        use rust_xlsxwriter::{Format as Style, Workbook};
        let mut book = Workbook::new();
        let bold = Style::new().set_bold();
        let time = Style::new().set_num_format("yyyy-mm-dd hh:mm:ss");
        let sheet = book.add_worksheet();
        sheet.set_name("Data")?;
        sheet.set_freeze_panes(1, 1)?;
        for (c, name) in self.columns.iter().enumerate() {
            sheet.write_with_format(0, c as u16, name, &bold)?;
            sheet.set_column_width(c as u16, name.chars().count().clamp(12, 45) as f64)?;
        }
        for (r, row) in self.rows.iter().enumerate() {
            let r = r as u32 + 1;
            for (c, cell) in row.iter().enumerate() {
                let c = c as u16;
                match cell {
                    Cell::Empty => {}
                    Cell::Text(t) => drop(sheet.write(r, c, t)?),
                    Cell::Number(n) => drop(sheet.write(r, c, *n)?),
                    Cell::Time(ms) => drop(sheet.write_datetime_with_format(r, c, local(*ms).naive_local(), &time)?),
                }
            }
        }
        Ok(book.save_to_buffer()?)
    }
}

fn with_unit(label: String, kind: Kind) -> String {
    if kind.unit().is_empty() { label } else { format!("{label} [{}]", kind.unit()) }
}

/// Recorded history of the given sensors; of all sensors when `ids` is empty.
pub fn history(hub: &Hub, ids: &[String], seconds: u64) -> Result<Table> {
    let sensors: Vec<SensorView> =
        hub.snapshot().sensors.into_iter().filter(|s| ids.is_empty() || ids.contains(&s.id)).collect();
    ensure!(!sensors.is_empty(), "none of the chosen sensors exist");
    let ids: Vec<String> = sensors.iter().map(|s| s.id.clone()).collect();
    let data = hub.record_of(&ids, seconds, None);
    let mut columns = vec!["Time".to_string()];
    for s in &sensors {
        let mut name = with_unit(format!("{} / {}", s.device, s.name), s.kind);
        // Two equal names would overwrite each other in JSON.
        if columns.contains(&name) {
            name = format!("{name} ({})", s.id);
        }
        columns.push(name);
    }
    let rows = data.times.iter().enumerate().map(|(i, t)| {
        let values = ids.iter().map(|id| {
            // Undo the f32 rounding noise (0.1 stored as 0.10000000149).
            let v = data.series.get(id).and_then(|s| s.get(i).copied().flatten());
            v.map_or(Cell::Empty, |v| Cell::Number(v.to_string().parse().unwrap_or(v as f64)))
        });
        std::iter::once(Cell::Time(*t)).chain(values).collect()
    });
    let rows = rows.collect();
    Ok(Table { columns, rows })
}

/// The hottest or highest value of one kind in a report.
pub fn peak(report: &Report, category: crate::model::Category, kind: Kind) -> Option<f64> {
    let values = report.sensors.iter().filter(|s| s.category == category && s.kind == kind).map(|s| s.max);
    values.max_by(f64::total_cmp)
}

/// One row per benchmark run.
pub fn comparison(reports: &[Report]) -> Table {
    use crate::model::Category::{Cpu, Gpu};
    let mut units: Vec<String> = Vec::new();
    for s in reports.iter().flat_map(|r| &r.scores) {
        if !units.contains(&s.unit) {
            units.push(s.unit.clone());
        }
    }
    let mut columns: Vec<String> = ["Run", "Started", "Result", "Errors", "Duration [s]"].map(String::from).into();
    columns.extend(units.iter().map(|u| format!("Score [{u}]")));
    let sensors = [
        ("CPU peak [°C]", Cpu, Kind::Temperature),
        ("CPU peak power [W]", Cpu, Kind::Power),
        ("GPU peak [°C]", Gpu, Kind::Temperature),
        ("GPU peak power [W]", Gpu, Kind::Power),
    ];
    columns.extend(sensors.iter().map(|s| s.0.to_string()));
    columns.push("Throttling".into());
    columns.push("Hardware errors".into());
    let optional = |v: Option<f64>| v.map_or(Cell::Empty, Cell::Number);
    let rows = reports.iter().map(|r| {
        let outcome =
            serde_json::to_value(r.outcome).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let mut row = vec![
            Cell::Text(r.name.clone()),
            Cell::Time(r.started),
            Cell::Text(outcome),
            Cell::Number(r.errors as f64),
            Cell::Number(r.ran_seconds),
        ];
        row.extend(units.iter().map(|u| optional(r.scores.iter().find(|s| s.unit == *u).map(|s| s.value))));
        row.extend(sensors.iter().map(|(_, category, kind)| optional(peak(r, *category, *kind))));
        row.push(Cell::Text(r.throttling.join("; ")));
        row.push(Cell::Text(r.hardware.join("; ")));
        row
    });
    let rows = rows.collect();
    Table { columns, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table {
            columns: vec!["Time".into(), "A, b|c".into()],
            rows: vec![vec![Cell::Time(0), Cell::Number(1.25)], vec![Cell::Time(1000), Cell::Empty]],
        }
    }

    #[test]
    fn every_format() {
        let get = |f| String::from_utf8(table().write(f).unwrap()).unwrap();
        let csv = get(Format::Csv);
        assert!(csv.starts_with("Time,\"A, b|c\"\n") && csv.lines().nth(1).unwrap().ends_with(",1.25"));
        assert!(csv.lines().nth(2).unwrap().ends_with(','));
        assert!(get(Format::Tsv).starts_with("Time\tA, b|c\n"));
        assert!(get(Format::Md).starts_with("| Time | A, b\\|c |\n| --- | --- |\n"));
        let json: Value = serde_json::from_str(&get(Format::Json)).unwrap();
        assert_eq!((json[0]["A, b|c"].as_f64(), json[1]["A, b|c"].is_null()), (Some(1.25), true));
        assert_eq!(get(Format::Jsonl).lines().count(), 2);
        assert!(get(Format::Html).contains("<th>A, b|c</th>"));
        assert!(table().write(Format::Xlsx).unwrap().starts_with(b"PK"));
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(45.0), "45");
        assert_eq!(number(0.12345), "0.1235");
        assert_eq!(number(123_456_789.0), "123456789");
        assert_eq!(number(-0.00001), "0");
    }
}
