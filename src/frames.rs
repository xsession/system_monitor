//! Frame times recorded by MangoHud or PresentMon: how smooth did a game run?

use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Frames {
    /// The program, where the file names it.
    pub program: Option<String>,
    pub frames: usize,
    pub seconds: f64,
    pub average_fps: f64,
    /// Average of the slowest 1 % and 0.1 % of the frames.
    pub low1_fps: f64,
    pub low01_fps: f64,
    /// Frame times in milliseconds that half, 95 % and 99 % of the frames stay below.
    pub median_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub worst_ms: f64,
    /// Frames that took over 2.5 times as long as the 20 before them.
    pub stutters: usize,
    /// Mean and highest of the other columns.
    pub others: Vec<Other>,
    pub notes: Vec<String>,
    /// Mean and slowest frame times for a chart, in milliseconds over seconds.
    pub times: Vec<f64>,
    pub mean: Vec<f64>,
    pub high: Vec<f64>,
}

#[derive(Debug, Serialize)]
pub struct Other {
    pub name: &'static str,
    pub unit: &'static str,
    pub mean: f64,
    pub max: f64,
}

/// Column names of both programs, old and new.
const FRAME: [&str; 4] = ["frametime", "msbetweenpresents", "msbetweenappstart", "msbetweensimulationstart"];
const OTHERS: [(&str, &str, &str); 6] = [
    ("cpu_load", "CPU load", "%"),
    ("gpu_load", "GPU load", "%"),
    ("cpu_temp", "CPU temperature", "°C"),
    ("gpu_temp", "GPU temperature", "°C"),
    ("cpu_power", "CPU power", "W"),
    ("gpu_power", "GPU power", "W"),
];
const POINTS: usize = 1000;

pub fn parse(text: &str) -> Result<Frames> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    // MangoHud puts a description of the PC before the table.
    let header: Vec<String> = lines
        .by_ref()
        .take(50)
        .map(|l| l.split(',').map(|c| c.trim().to_lowercase()).collect::<Vec<_>>())
        .find(|cells| cells.iter().any(|c| FRAME.contains(&c.as_str())))
        .context("this is not a frame time recording from MangoHud or PresentMon")?;
    let column = |name: &str| header.iter().position(|h| h == name);
    let frame = FRAME.iter().find_map(|f| column(f)).context("no frame times")?;
    let app = column("application");
    let elapsed = column("elapsed");
    let gpu_busy = column("gpubusy").or(column("msgpubusy")).or(column("msgpuactive"));

    let rows: Vec<Vec<&str>> = lines.map(|l| l.split(',').map(str::trim).collect()).collect();
    // PresentMon records every program at once; keep the one that drew most.
    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
    if let Some(app) = app {
        for r in &rows {
            *counts.entry(r.get(app).copied().unwrap_or("")).or_default() += 1;
        }
    }
    let program = counts.iter().max_by_key(|(_, n)| **n).map(|(name, _)| *name);
    let number = |r: &[&str], c: usize| r.get(c)?.parse::<f64>().ok().filter(|v| v.is_finite());
    let kept: Vec<(&Vec<&str>, f64)> = rows
        .iter()
        .filter(|r| app.is_none_or(|a| r.get(a).copied() == program))
        .filter_map(|r| Some((r, number(r, frame).filter(|v| *v > 0.0)?)))
        .collect();
    ensure!(kept.len() >= 2, "the file contains no frames");

    let ms: Vec<f64> = kept.iter().map(|(_, v)| *v).collect();
    let total: f64 = ms.iter().sum();
    let mut sorted = ms.clone();
    sorted.sort_by(f64::total_cmp);
    let below = |share: f64| sorted[((sorted.len() as f64 * share).ceil() as usize).clamp(1, sorted.len()) - 1];
    let slowest = |share: f64| {
        let n = ((sorted.len() as f64 * share).ceil() as usize).max(1);
        1000.0 * n as f64 / sorted[sorted.len() - n..].iter().sum::<f64>()
    };
    let stutters = ms.windows(21).filter(|w| w[20] > 2.5 * w[..20].iter().sum::<f64>() / 20.0).count();

    let mut others = Vec::new();
    for (key, name, unit) in OTHERS {
        let values: Vec<f64> =
            column(key).map(|c| kept.iter().filter_map(|(r, _)| number(r, c)).collect()).unwrap_or_default();
        let max = values.iter().copied().fold(0.0, f64::max);
        if max > 0.0 {
            others.push(Other { name, unit, mean: values.iter().sum::<f64>() / values.len() as f64, max });
        }
    }
    let mut notes = Vec::new();
    let busy = gpu_busy.map(|c| kept.iter().filter_map(|(r, _)| number(r, c)).sum::<f64>() / total * 100.0);
    let load = busy.or(others.iter().find(|o| o.name == "GPU load").map(|o| o.mean));
    match load {
        Some(l) if l >= 95.0 => {
            notes.push(format!("The GPU was busy {:.0} % of the time, so it set the pace.", l.min(100.0)));
        }
        Some(l) if l < 80.0 => notes.push(format!(
            "The GPU was busy only {l:.0} % of the time. The processor, a frame limit or vertical sync set the pace."
        )),
        _ => {}
    }
    if counts.len() > 1 {
        let rest = counts.len() - 1;
        notes.push(format!("{rest} other program{} left out.", if rest == 1 { " was" } else { "s were" }));
    }
    let mut seconds = total / 1000.0;
    let span = elapsed.and_then(|c| Some((number(kept.last()?.0, c)? - number(kept[0].0, c)?) / 1e9));
    if let Some(span) = span.filter(|s| *s > seconds * 1.25) {
        seconds = span;
        notes.push(
            "MangoHud noted only a sample of the frames, so the lows and stutters are not reliable. \
             Set log_interval=0 to record them all."
                .into(),
        );
    }

    let bucket = ms.len().div_ceil(POINTS);
    let (mut times, mut mean, mut high) = (vec![], vec![], vec![]);
    let mut at = 0.0;
    let scale = seconds / (total / 1000.0);
    for part in ms.chunks(bucket) {
        let sum: f64 = part.iter().sum();
        times.push((at + sum / 2.0) / 1000.0 * scale);
        mean.push(sum / part.len() as f64);
        high.push(part.iter().copied().fold(0.0, f64::max));
        at += sum;
    }
    Ok(Frames {
        program: program.filter(|p| !p.is_empty()).map(String::from),
        frames: ms.len(),
        seconds,
        average_fps: 1000.0 * ms.len() as f64 / total,
        low1_fps: slowest(0.01),
        low01_fps: slowest(0.001),
        median_ms: below(0.5),
        p95_ms: below(0.95),
        p99_ms: below(0.99),
        worst_ms: sorted[sorted.len() - 1],
        stutters,
        others,
        notes,
        times,
        mean,
        high,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mangohud() {
        let mut t = String::from(
            "v1\n0.8.4\n---SYSTEM INFO---\nos,cpu,gpu\nLinux,i7,GTX\n---FRAME METRICS---\nfps,frametime,gpu_load,cpu_temp,elapsed\n",
        );
        let mut at = 0.0;
        for i in 0..200 {
            let ms = if i == 100 { 100.0 } else { 10.0 };
            at += ms;
            t += &format!("{},{ms},99,70,{}\n", 1000.0 / ms, at * 1e6);
        }
        let f = parse(&t).unwrap();
        assert_eq!((f.frames, f.stutters, f.worst_ms, f.median_ms), (200, 1, 100.0, 10.0));
        assert!((f.average_fps - 200.0 / 2.09).abs() < 0.01, "{}", f.average_fps);
        // The slowest two frames took 110 ms together.
        assert!((f.low1_fps - 2000.0 / 110.0).abs() < 0.01, "{}", f.low1_fps);
        assert_eq!(f.others.iter().map(|o| o.name).collect::<Vec<_>>(), ["GPU load", "CPU temperature"]);
        assert!(f.notes.len() == 1 && f.notes[0].contains("GPU was busy 99 %"), "{:?}", f.notes);
        assert_eq!(f.times.len(), 200);
    }

    #[test]
    fn reads_presentmon_and_keeps_the_busiest_program() {
        let mut t = String::from("Application,ProcessID,MsBetweenPresents,MsGPUBusy\r\ndwm.exe,1,16.6,1\r\n");
        for _ in 0..50 {
            t += "game.exe,2,8.0,4.0\r\n";
        }
        t += "game.exe,2,NA,NA\r\n";
        let f = parse(&t).unwrap();
        assert_eq!((f.program.as_deref(), f.frames, f.average_fps), (Some("game.exe"), 50, 125.0));
        assert!(f.notes[0].contains("only 50 %") && f.notes[1].contains("1 other program was"), "{:?}", f.notes);
        assert!(parse("a,b\n1,2\n").is_err() && parse("").is_err() && parse("frametime\n").is_err());
    }
}
