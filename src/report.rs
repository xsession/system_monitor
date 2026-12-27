//! Reports as self-contained web pages: test runs with their charts, and the
//! whole system. They open anywhere and print to PDF from the browser.

use std::fmt::Write;

use crate::drivers;
use crate::export::{self, Table};
use crate::hub::Snapshot;
use crate::inventory::Section;
use crate::model::{Category, Kind, format_value};
use crate::stress::{Outcome, Report, SensorSummary};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const STYLE: &str = "
:root{color-scheme:light;font:12px/1.45 system-ui,sans-serif;color:#1b2127;background:#fff}
body{margin:0 auto;max-width:1100px;padding:20px}h1{font-size:18px;margin:0 0 2px}
h2{font-size:14px;margin:22px 0 6px;border-bottom:1px solid #c3c9d0;padding-bottom:3px}h3{font-size:12px;margin:12px 0 4px}
p{margin:4px 0}.muted{color:#5a646e}table{border-collapse:collapse;width:100%;font-size:11px;margin:4px 0}
th,td{text-align:left;padding:2px 8px 2px 0;border-bottom:1px solid #d9dde2;vertical-align:top}
th{color:#5a646e;font-weight:600}.n{text-align:right;font-family:ui-monospace,Consolas,monospace;white-space:nowrap}
.good{color:#1f7a3d}.bad{color:#c62a30}b.good::before{content:'✓ '}b.bad::before{content:'✕ '}
.charts{display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:12px}svg{width:100%;height:auto}
.key{display:inline-block;width:12px;height:3px;margin:0 5px 3px 0}.legend span{margin-right:14px}
code{font-family:ui-monospace,Consolas,monospace}td:first-child{min-width:130px}section{break-inside:avoid-page}";

pub fn page(title: &str, body: &str) -> String {
    let title = escape(title);
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{title}</title><style>{STYLE}</style></head><body>\n{body}\n</body></html>\n"
    )
}

pub fn table(t: &Table) -> String {
    let mut out = String::from("<table>");
    if t.columns.iter().any(|c| !c.is_empty()) {
        out.push_str("<thead><tr>");
        for c in &t.columns {
            let _ = write!(out, "<th>{}</th>", escape(c));
        }
        out.push_str("</tr></thead>");
    }
    out.push_str("<tbody>\n");
    for r in &t.rows {
        out.push_str("<tr>");
        for c in r {
            let class = if matches!(c, export::Cell::Number(_)) { " class=\"n\"" } else { "" };
            let _ = write!(out, "<td{class}>{}</td>", escape(&export::text(c)));
        }
        out.push_str("</tr>\n");
    }
    out + "</tbody></table>"
}

fn rows(head: &[&str], rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let columns = head.iter().map(|h| h.to_string()).collect();
    let rows = rows.into_iter().map(|r| r.into_iter().map(export::Cell::Text).collect()).collect();
    table(&Table { columns, rows })
}

/// Colours that stay apart for colour-blind readers, always in this order.
const COLOURS: [&str; 8] = ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"];

/// Lines over the run time, one chart per kind of sensor.
fn chart(times: &[f32], sensors: &[&SensorSummary], kind: Kind) -> String {
    let known = || sensors.iter().flat_map(|s| s.samples.iter().flatten().copied());
    let (Some(min), Some(max)) = (known().min_by(f32::total_cmp), known().max_by(f32::total_cmp)) else {
        return String::new();
    };
    let zero = kind == Kind::Power;
    let (low, high) = (if zero { 0.0 } else { min }, if max - min < 1.0 { max + 1.0 } else { max });
    let end = times.last().copied().unwrap_or(1.0).max(1.0);
    let (w, h, left, bottom) = (460.0, 170.0, 62.0, 20.0);
    let x = |t: f32| left + t / end * (w - left - 6.0);
    let y = |v: f32| 8.0 + (1.0 - (v - low) / (high - low)) * (h - bottom - 8.0);
    let mut out = format!("<div><svg viewBox=\"0 0 {w} {h}\" role=\"img\">");
    for i in 0..=3 {
        let v = low + (high - low) * i as f32 / 3.0;
        let (at, label) = (y(v), format_value(kind, f64::from(v)));
        let _ = write!(
            out,
            "<path d=\"M{left} {at:.1}H{w}\" stroke=\"#d9dde2\"/><text x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"10\" fill=\"#5a646e\">{label}</text>",
            left - 5.0,
            at + 3.5
        );
    }
    for (t, anchor) in [(0.0, "start"), (end / 2.0, "middle"), (end, "end")] {
        let label = format_value(Kind::Duration, f64::from(t));
        let _ = write!(
            out,
            "<text x=\"{:.0}\" y=\"{:.0}\" text-anchor=\"{anchor}\" font-size=\"10\" fill=\"#5a646e\">{label}</text>",
            x(t),
            h - 5.0
        );
    }
    for (s, colour) in sensors.iter().zip(COLOURS) {
        let (mut d, mut pen) = (String::new(), 'M');
        for (t, v) in times.iter().zip(&s.samples) {
            match v {
                Some(v) => {
                    let _ = write!(d, "{pen}{:.1} {:.1}", x(*t), y(*v));
                    pen = 'L';
                }
                None => pen = 'M',
            }
        }
        let _ = write!(out, "<path d=\"{d}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"1.8\"/>");
    }
    out.push_str("</svg><div class=\"legend muted\">");
    for (s, colour) in sensors.iter().zip(COLOURS) {
        let _ = write!(out, "<span><i class=\"key\" style=\"background:{colour}\"></i>{}</span>", escape(&s.label));
    }
    out + "</div></div>"
}

fn verdict(o: Outcome) -> (&'static str, &'static str) {
    match o {
        Outcome::Passed => ("good", "Passed"),
        Outcome::Errors => ("bad", "Errors found"),
        Outcome::Overheated => ("bad", "Stopped: too hot"),
        Outcome::Cancelled => ("muted", "Stopped by the user"),
        Outcome::Unavailable => ("muted", "Could not run"),
    }
}

fn run(r: &Report) -> String {
    let (tone, word) = verdict(r.outcome);
    let started = export::local(r.started).format("%Y-%m-%d %H:%M:%S");
    let mut out = format!(
        "<section><h2>{}</h2><p><b class=\"{tone}\">{word}</b> {}</p><p class=\"muted\">Started {started}, ran for {}.</p>",
        escape(&r.name),
        escape(&r.message),
        format_value(Kind::Duration, r.ran_seconds)
    );
    let scores = r.scores.iter().map(|s| vec![s.unit.clone(), format!("{:.2}", s.value)]);
    if !r.scores.is_empty() {
        out.push_str(&rows(&["Score", "Value"], scores));
    }
    for (title, list) in [("Slowed down", &r.throttling), ("Hardware errors", &r.hardware)] {
        if !list.is_empty() {
            let _ = write!(out, "<p>{title}: {}</p>", escape(&list.join("; ")));
        }
    }
    let bad = r.workers.iter().filter(|w| w.errors > 0);
    let bad: Vec<_> =
        bad.map(|w| vec![w.label.clone(), w.errors.to_string(), w.first_error.clone().unwrap_or_default()]).collect();
    if !bad.is_empty() {
        out.push_str(&rows(&["Where", "Errors", "First error"], bad));
    }
    out.push_str("<div class=\"charts\">");
    for kind in [Kind::Temperature, Kind::Power, Kind::Clock, Kind::Fan] {
        let mut own: Vec<_> = r.sensors.iter().filter(|s| s.kind == kind && !s.samples.is_empty()).collect();
        // The busiest ones matter most; more than eight lines cannot be told apart.
        own.sort_by(|a, b| b.max.total_cmp(&a.max));
        own.truncate(COLOURS.len());
        out.push_str(&chart(&r.times, &own, kind));
    }
    out.push_str("</div>");
    let sensors = r.sensors.iter().map(|s| {
        let f = |v| format_value(s.kind, v);
        vec![s.label.clone(), f(s.min), f(s.avg), f(s.max)]
    });
    out + &rows(&["Sensor", "Lowest", "Average", "Highest"], sensors) + "</section>"
}

/// Scores share a column here: with many kinds of test, one column each would not fit a page.
fn comparison(reports: &[Report]) -> String {
    let row = |r: &Report| {
        let peak = |c, k| export::peak(r, c, k).map_or("-".into(), |v| format_value(k, v));
        vec![
            r.name.clone(),
            export::local(r.started).format("%Y-%m-%d %H:%M:%S").to_string(),
            verdict(r.outcome).1.to_string(),
            r.scores.iter().map(|s| format!("{:.2} {}", s.value, s.unit)).collect::<Vec<_>>().join(", "),
            peak(Category::Cpu, Kind::Temperature),
            peak(Category::Gpu, Kind::Temperature),
            peak(Category::Cpu, Kind::Power),
            peak(Category::Gpu, Kind::Power),
        ]
    };
    let head = ["Run", "Started", "Result", "Scores", "CPU peak", "GPU peak", "CPU power", "GPU power"];
    rows(&head, reports.iter().map(row))
}

/// One or more test runs, compared and in detail.
pub fn runs(reports: &[Report]) -> String {
    let mut body = String::from(
        "<h1>Test report</h1><p class=\"muted\">Made by System Monitor on this PC. It describes these runs only and is not a certificate.</p>",
    );
    if reports.len() > 1 {
        let _ = write!(body, "<h2>Comparison</h2>{}", comparison(reports));
    }
    body.extend(reports.iter().map(run));
    page("Test report", &body)
}

/// Everything known about this PC.
pub fn system(info: &[Section], drivers: &drivers::Report, now: &Snapshot) -> String {
    let made = export::local(now.time).format("%Y-%m-%d %H:%M");
    let mut body = format!(
        "<h1>System report</h1><p class=\"muted\">{} · {made}. Serial numbers are left out.</p>",
        escape(&drivers.system)
    );
    for s in info {
        let list = s.rows.iter().map(|(k, v)| vec![k.clone(), v.clone()]);
        let _ = write!(body, "<section><h2>{}</h2>{}</section>", escape(&s.title), rows(&["", ""], list));
    }
    let fixes = |f: &[drivers::Fix]| {
        let one = |f: &drivers::Fix| f.command.as_ref().map_or(f.text.clone(), |c| format!("{} {c}", f.text));
        f.iter().map(one).collect::<Vec<_>>().join(" ")
    };
    let word = |s| format!("{s:?}");
    let _ = write!(body, "<h2>Driver findings</h2>");
    body.push_str(&rows(
        &["Status", "Finding", "Details", "What to do"],
        drivers.findings.iter().map(|f| vec![word(f.status), f.title.clone(), f.detail.clone(), fixes(&f.fixes)]),
    ));
    body.push_str("<h2>Devices and drivers</h2>");
    body.push_str(&rows(
        &["Status", "Device", "Driver", "Version", "What to do"],
        drivers.devices.iter().map(|d| {
            let text = |o: &Option<String>| o.clone().unwrap_or_default();
            vec![word(d.status), d.name.clone(), text(&d.driver), text(&d.version), fixes(&d.fixes)]
        }),
    ));
    body.push_str("<h2>Sensors</h2>");
    body.push_str(&rows(
        &["Device", "Sensor", "Now", "Lowest", "Highest"],
        now.sensors.iter().filter(|s| !s.hidden && !s.id.starts_with("remote/")).map(|s| {
            let f = |v| format_value(s.kind, v);
            vec![s.device.clone(), s.name.clone(), s.value.map_or("-".into(), f), f(s.min), f(s.max)]
        }),
    ));
    page("System report", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_devices_cannot_inject_markup() {
        let sensor = SensorSummary {
            id: "t".into(),
            label: "<script>x</script>".into(),
            category: Category::Cpu,
            kind: Kind::Temperature,
            min: 40.0,
            avg: 50.0,
            max: 60.0,
            samples: vec![Some(40.0), None, Some(60.0)],
        };
        let r = Report {
            id: "1-0".into(),
            started: 0,
            name: "CPU & \"more\"".into(),
            config: Default::default(),
            outcome: Outcome::Passed,
            message: "Fine.".into(),
            ran_seconds: 3.0,
            errors: 0,
            scores: vec![],
            workers: vec![],
            sensors: vec![sensor],
            throttling: vec![],
            hardware: vec![],
            times: vec![0.0, 1.0, 2.0],
        };
        let html = runs(&[r.clone(), r]);
        assert!(!html.contains("<script"));
        assert!(html.contains("CPU &amp; &quot;more&quot;") && html.contains("&lt;script&gt;"));
        assert_eq!(html.matches("<svg").count(), 2);
        assert!(!html.contains("NaN"));
    }
}
