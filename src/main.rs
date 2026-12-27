use std::net::IpAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use system_monitor::config::Config;
use system_monitor::drivers::Status;
use system_monitor::export::{self, Format, Table};
use system_monitor::hub::Hub;
use system_monitor::model::format_value;
use system_monitor::server::{self, Options};
use system_monitor::stress::{self, Outcome, Runner, Simd, Test};

/// Hardware monitor, driver scanner, stability tests and benchmarks.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Settings file (default: system-monitor/config.toml in your config folder)
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the dashboard (this is the default)
    Serve(Serve),
    /// Print all sensors
    Sensors {
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
        /// Keep printing until Ctrl+C
        #[arg(long)]
        watch: bool,
    },
    /// List devices with their drivers, problems and fixes
    Drivers {
        #[arg(long)]
        json: bool,
        /// Show only what needs attention
        #[arg(long)]
        problems: bool,
    },
    /// Describe the hardware
    Info {
        #[arg(long)]
        json: bool,
    },
    /// Record sensors to a file for a while
    Record {
        /// How long to record, in seconds
        #[arg(long, default_value_t = 60)]
        seconds: u64,
        /// Sensor ids; `*` matches anything (default: all)
        #[arg(long = "sensor")]
        sensors: Vec<String>,
        /// File to create; its extension picks the format (csv, tsv, json, jsonl, xlsx, md)
        output: PathBuf,
    },
    /// Test stability: load the hardware and check every result
    Stress(StressArgs),
    /// Run benchmarks with different settings and compare them
    Bench(BenchArgs),
    /// Compare saved test and benchmark runs
    Reports {
        /// Report ids (default: all)
        ids: Vec<String>,
        #[arg(long, value_enum, default_value = "md")]
        format: Format,
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

#[derive(Parser)]
struct Serve {
    #[arg(long, default_value = "127.0.0.1")]
    address: IpAddr,
    #[arg(long, default_value_t = 8642)]
    port: u16,
    /// Password for the API; required when listening on the network
    #[arg(long, env = "SYSTEM_MONITOR_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Do not open the browser
    #[arg(long)]
    no_open: bool,
}

#[derive(clap::Args)]
struct Limits {
    /// Stop when the CPU stays at this temperature (°C)
    #[arg(long, default_value_t = 95.0)]
    cpu_limit: f64,
    /// Stop when the GPU stays at this temperature (°C)
    #[arg(long, default_value_t = 88.0)]
    gpu_limit: f64,
}

#[derive(clap::Args)]
struct StressArgs {
    #[arg(value_enum)]
    test: Test,
    #[arg(long, default_value_t = 60)]
    seconds: u64,
    #[arg(long)]
    threads: Option<usize>,
    #[arg(long, value_enum, default_value = "auto")]
    simd: Simd,
    /// RAM or GPU memory to test, in MiB
    #[arg(long)]
    memory_mb: Option<u64>,
    /// GPU number, as listed by `system-monitor stress gpu --list-gpus`
    #[arg(long, default_value_t = 0)]
    gpu: usize,
    #[arg(long)]
    list_gpus: bool,
    /// Keep going after a wrong result
    #[arg(long)]
    keep_going: bool,
    #[command(flatten)]
    limits: Limits,
}

#[derive(clap::Args)]
struct BenchArgs {
    #[arg(value_enum, default_value = "cpu")]
    test: Test,
    /// Seconds per run
    #[arg(long, default_value_t = 10)]
    seconds: u64,
    /// Pause between runs, so each starts equally cool
    #[arg(long, default_value_t = 5)]
    pause: u64,
    /// Thread counts to compare, such as 1,4,8
    #[arg(long, value_delimiter = ',')]
    threads: Vec<usize>,
    /// Instruction sets to compare, such as base,avx2
    #[arg(long, value_enum, value_delimiter = ',')]
    simd: Vec<Simd>,
    /// Memory sizes to compare, in MiB
    #[arg(long, value_delimiter = ',')]
    memory_mb: Vec<u64>,
    /// GPUs to compare, such as 0,1
    #[arg(long, value_delimiter = ',')]
    gpu: Vec<usize>,
    #[arg(long, value_enum, default_value = "md")]
    format: Format,
    #[arg(long)]
    output: Option<PathBuf>,
    #[command(flatten)]
    limits: Limits,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            // `system-monitor sensors | head` is not a failure.
            let pipe = e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe);
            if !pipe {
                eprintln!("Error: {e:#}");
            }
            if pipe { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
    }
}

fn run() -> Result<ExitCode> {
    use std::io::Write;
    let cli = Cli::parse();
    let config = Config::load(cli.config.as_deref())?;
    let mut out = std::io::stdout().lock();
    let default = || Command::Serve(Serve::parse_from(["serve"]));
    match cli.command.unwrap_or_else(default) {
        Command::Serve(s) => {
            drop(out);
            serve(config, s)?;
        }
        Command::Sensors { json, watch } => {
            let hub = started(config, false);
            // Rates need two polls.
            wait_for_polls(&hub, 2);
            loop {
                let s = hub.snapshot();
                if json {
                    writeln!(out, "{}", serde_json::to_string(&s)?)?;
                } else {
                    if watch {
                        write!(out, "\x1b[2J\x1b[H")?;
                    }
                    print_sensors(&mut out, &s)?;
                }
                out.flush()?;
                if !watch {
                    break;
                }
                std::thread::sleep(Duration::from_millis(hub.config.interval_ms));
            }
        }
        Command::Drivers { json, problems } => {
            let mut report = system_monitor::drivers::scan();
            let count = report.problems();
            if problems {
                report.devices.retain(|d| d.status <= Status::Warning);
                report.findings.retain(|f| f.status <= Status::Warning);
            }
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
            } else {
                print_drivers(&mut out, &report, count)?;
            }
        }
        Command::Info { json } => {
            let sections = system_monitor::inventory::collect();
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&sections)?)?;
            } else {
                for s in sections {
                    writeln!(out, "{}", s.title)?;
                    for (k, v) in s.rows {
                        writeln!(out, "  {k:<18} {v}")?;
                    }
                }
            }
        }
        Command::Record { seconds, sensors, output } => record(config, seconds, &sensors, &output)?,
        Command::Stress(a) => {
            if a.list_gpus {
                for g in stress::gpus() {
                    writeln!(out, "{}: {} ({})", g.index, g.name, g.driver)?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            let run = stress::Config {
                test: a.test,
                seconds: a.seconds,
                threads: a.threads,
                simd: a.simd,
                memory_mb: a.memory_mb,
                gpu: a.gpu,
                cpu_limit: a.limits.cpu_limit,
                gpu_limit: a.limits.gpu_limit,
                stop_on_error: !a.keep_going,
                label: None,
            };
            let reports = run_tests(config, vec![run], Duration::ZERO)?;
            for r in &reports {
                print_report(&mut out, r)?;
            }
            if reports.iter().any(|r| r.outcome != Outcome::Passed) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Bench(a) => {
            let runs = variants(&a);
            let reports = run_tests(config, runs, Duration::from_secs(a.pause))?;
            deliver(&mut out, &export::comparison(&reports), a.format, a.output.as_deref())?;
        }
        Command::Reports { ids, format, output } => {
            let mut reports = Runner::new(Hub::new(config)).saved();
            reports.retain(|r| ids.is_empty() || ids.contains(&r.id));
            ensure!(!reports.is_empty(), "there are no saved runs to compare");
            deliver(&mut out, &export::comparison(&reports), format, output.as_deref())?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// A hub that is polling. Tests follow temperatures closely, so they poll at least once a second.
fn started(mut config: Config, testing: bool) -> Arc<Hub> {
    if testing {
        config.interval_ms = config.interval_ms.min(1000);
    }
    let hub = Hub::new(config);
    hub.start();
    hub
}

fn wait_for_polls(hub: &Hub, count: u64) {
    while hub.current().0 < count {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn serve(config: Config, s: Serve) -> Result<()> {
    let options = Options { address: s.address, port: s.port, token: s.token };
    options.validate()?;
    let has_token = options.token.is_some();
    let hub = started(config, false);
    tokio::runtime::Runtime::new()?.block_on(async {
        let ready = |address: std::net::SocketAddr| {
            let host = if address.ip().is_unspecified() { "localhost".to_string() } else { address.ip().to_string() };
            let host = if address.is_ipv6() && host.contains(':') { format!("[{host}]") } else { host };
            let url = format!("http://{host}:{}", address.port());
            println!("System Monitor is running at {url}");
            if has_token {
                println!("Add #token=<your token> to the address, or enter it when asked.");
            }
            println!("Press Ctrl+C to stop.");
            if !s.no_open
                && let Err(e) = open::that_detached(&url)
            {
                eprintln!("Could not open the browser: {e}");
            }
        };
        let (send, receive) = tokio::sync::oneshot::channel::<()>();
        let mut send = Some(send);
        ctrlc::set_handler(move || drop(send.take()))?;
        server::serve(hub.clone(), options, ready, async { drop(receive.await) }).await
    })?;
    if let Some(log) = hub.stop_log() {
        println!("Saved {} rows to {}", log.rows, log.path.display());
    }
    Ok(())
}

fn record(config: Config, seconds: u64, sensors: &[String], output: &std::path::Path) -> Result<()> {
    let extension = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let format = <Format as clap::ValueEnum>::from_str(&extension, true)
        .map_err(|_| anyhow::anyhow!("\"{extension}\" is not a known format; use csv, tsv, json, jsonl, xlsx or md"))?;
    ensure!((1..=86_400).contains(&seconds), "record between 1 second and 24 hours");
    let mut config = config;
    config.history = config.history.max((seconds * 1000 / config.interval_ms) as usize + 10);
    // Fail before recording, not after.
    let mut file =
        std::fs::File::create_new(output).with_context(|| format!("could not create {}", output.display()))?;
    let hub = started(config, false);
    wait_for_polls(&hub, 2);
    let interrupted = interrupt_flag()?;
    eprintln!("Recording for {seconds} s. Ctrl+C stops early and keeps the data.");
    let begin = std::time::Instant::now();
    while begin.elapsed() < Duration::from_secs(seconds) && !interrupted.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let ids: Vec<String> = hub
        .snapshot()
        .sensors
        .into_iter()
        .map(|s| s.id)
        .filter(|id| sensors.is_empty() || sensors.iter().any(|p| p == id || system_monitor::util::glob(p, id)))
        .collect();
    let table = if ids.is_empty() {
        Err(anyhow::anyhow!("no sensor matches; `system-monitor sensors --json` lists the ids"))
    } else {
        export::history(&hub, &ids, seconds)
    };
    match table.and_then(|t| Ok((t.write(format)?, t.rows.len()))) {
        Ok((bytes, rows)) => {
            std::io::Write::write_all(&mut file, &bytes)?;
            eprintln!("Saved {rows} rows from {} sensors to {}", ids.len(), output.display());
            Ok(())
        }
        Err(e) => {
            drop(file);
            let _ = std::fs::remove_file(output); // Our own empty file.
            Err(e)
        }
    }
}

fn interrupt_flag() -> Result<Arc<AtomicBool>> {
    let flag = Arc::new(AtomicBool::new(false));
    let set = flag.clone();
    ctrlc::set_handler(move || set.store(true, Relaxed))?;
    Ok(flag)
}

/// Every combination of the settings that matter for the chosen test.
fn variants(a: &BenchArgs) -> Vec<stress::Config> {
    fn options<T: Copy>(list: &[T], relevant: bool) -> Vec<Option<T>> {
        if list.is_empty() || !relevant { vec![None] } else { list.iter().copied().map(Some).collect() }
    }
    let on_gpu = matches!(a.test, Test::Gpu | Test::Vram);
    let mut out = Vec::new();
    for threads in options(&a.threads, !on_gpu) {
        for simd in options(&a.simd, matches!(a.test, Test::Cpu | Test::Power)) {
            for memory_mb in options(&a.memory_mb, matches!(a.test, Test::Memory | Test::Vram)) {
                for gpu in options(&a.gpu, on_gpu || a.test == Test::Power) {
                    out.push(stress::Config {
                        test: a.test,
                        seconds: a.seconds,
                        threads,
                        simd: simd.unwrap_or_default(),
                        memory_mb,
                        gpu: gpu.unwrap_or(0),
                        cpu_limit: a.limits.cpu_limit,
                        gpu_limit: a.limits.gpu_limit,
                        ..Default::default()
                    });
                }
            }
        }
    }
    out
}

fn run_tests(config: Config, runs: Vec<stress::Config>, pause: Duration) -> Result<Vec<stress::Report>> {
    let hub = started(config, true);
    let runner = Runner::new(hub);
    runner.start(runs, pause)?;
    let interrupted = interrupt_flag()?;
    let mut last = String::new();
    while let Some(p) = runner.progress() {
        if interrupted.load(Relaxed) {
            runner.cancel();
        }
        let scores: Vec<_> = p.scores.iter().map(|s| format!("{:.1} {}", s.value, s.unit)).collect();
        let state = if p.cooling_down {
            "cooling down".into()
        } else {
            format!("{:.0} of {} s, {} errors", p.elapsed, p.config.seconds, p.errors)
        };
        let line = format!("[{}/{}] {}: {state}  {}", p.position, p.total, p.name, scores.join(", "));
        if line != last {
            eprint!("\r\x1b[K{line}");
            last = line;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    eprintln!("\r\x1b[K");
    Ok(runner.latest())
}

fn deliver(
    out: &mut impl std::io::Write,
    table: &Table,
    format: Format,
    output: Option<&std::path::Path>,
) -> Result<()> {
    let bytes = table.write(format)?;
    match output {
        Some(path) => {
            let mut file =
                std::fs::File::create_new(path).with_context(|| format!("could not create {}", path.display()))?;
            std::io::Write::write_all(&mut file, &bytes)?;
            eprintln!("Saved to {}", path.display());
        }
        None => {
            ensure!(format != Format::Xlsx, "an Excel file needs --output");
            out.write_all(&bytes)?;
        }
    }
    Ok(())
}

fn print_sensors(out: &mut impl std::io::Write, s: &system_monitor::hub::Snapshot) -> Result<()> {
    let mut devices: Vec<&str> = Vec::new();
    for x in &s.sensors {
        if !devices.contains(&x.device.as_str()) {
            devices.push(&x.device);
        }
    }
    for device in devices {
        writeln!(out, "{device}")?;
        for x in s.sensors.iter().filter(|x| x.device == device) {
            let value = x.value.map_or("-".into(), |v| format_value(x.kind, v));
            let limit = x.limit.map(|l| format!("   limit {}", format_value(x.kind, l))).unwrap_or_default();
            writeln!(out, "  {:<30} {value:>14}{limit}", x.name)?;
        }
    }
    for note in &s.notes {
        writeln!(out, "Note: {note}")?;
    }
    Ok(())
}

fn status_word(s: Status) -> &'static str {
    match s {
        Status::Ok => "OK",
        Status::Info => "INFO",
        Status::Warning => "WARNING",
        Status::Missing => "NO DRIVER",
        Status::Failed => "FAILED",
    }
}

fn print_drivers(out: &mut impl std::io::Write, r: &system_monitor::drivers::Report, problems: usize) -> Result<()> {
    let fixes = |out: &mut dyn std::io::Write, fixes: &[system_monitor::drivers::Fix]| -> std::io::Result<()> {
        for f in fixes {
            writeln!(out, "      Fix: {}", f.text)?;
            if let Some(c) = &f.command {
                writeln!(out, "           {c}")?;
            }
        }
        Ok(())
    };
    writeln!(out, "{}\n", r.system)?;
    for f in &r.findings {
        writeln!(out, "{:<10} {}\n      {}", status_word(f.status), f.title, f.detail)?;
        fixes(out, &f.fixes)?;
    }
    for d in &r.devices {
        writeln!(out, "{:<10} {}  [{}]", status_word(d.status), d.name, d.id)?;
        writeln!(
            out,
            "      Driver: {}  {}",
            d.driver.as_deref().unwrap_or("none"),
            d.version.as_deref().unwrap_or("")
        )?;
        for p in &d.problems {
            writeln!(out, "      {p}")?;
        }
        fixes(out, &d.fixes)?;
    }
    for n in &r.notes {
        writeln!(out, "Note: {n}")?;
    }
    writeln!(
        out,
        "\n{} devices shown, {problems} problem{} found.",
        r.devices.len(),
        if problems == 1 { "" } else { "s" }
    )?;
    Ok(())
}

fn print_report(out: &mut impl std::io::Write, r: &stress::Report) -> Result<()> {
    let outcome = match r.outcome {
        Outcome::Passed => "PASSED",
        Outcome::Errors => "ERRORS FOUND",
        Outcome::Overheated => "STOPPED: TOO HOT",
        Outcome::Cancelled => "CANCELLED",
        Outcome::Unavailable => "COULD NOT RUN",
    };
    writeln!(out, "{outcome}: {} ({:.0} s)\n  {}", r.name, r.ran_seconds, r.message)?;
    for s in &r.scores {
        writeln!(out, "  Score: {:.1} {}", s.value, s.unit)?;
    }
    for w in r.workers.iter().filter(|w| w.errors > 0) {
        writeln!(out, "  {}: {} errors, first: {}", w.label, w.errors, w.first_error.as_deref().unwrap_or("unknown"))?;
    }
    for s in &r.sensors {
        writeln!(
            out,
            "  {:<46} avg {:>12}   max {:>12}",
            s.label,
            format_value(s.kind, s.avg),
            format_value(s.kind, s.max)
        )?;
    }
    for t in &r.throttling {
        writeln!(out, "  Slowed down: {t}")?;
    }
    Ok(())
}
