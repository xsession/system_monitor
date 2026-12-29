use std::net::IpAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use system_monitor::ai::mcp;
use system_monitor::ai::tools::{SKILLS, TOOLS, about};
use system_monitor::config::Config;
use system_monitor::drivers::Status;
use system_monitor::export::{self, Format};
use system_monitor::hub::Hub;
use system_monitor::model::format_value;
use system_monitor::project;
use system_monitor::server::{self, Options};
use system_monitor::stress::{self, Load, Outcome, Runner, Simd, Test};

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
    /// Judge the drives, explain slowdowns, and list recent crashes
    Health {
        #[arg(long)]
        json: bool,
    },
    /// Show what takes the space in a folder, and what grew since an earlier scan
    Space {
        /// Folder or drive to scan
        #[arg(default_value = if cfg!(windows) { "C:\\" } else { "/" })]
        folder: PathBuf,
        /// How many folders and files to list
        #[arg(long, default_value_t = 20)]
        top: usize,
        #[arg(long)]
        json: bool,
    },
    /// Search a drive for bad sectors, by reading only; without a drive, list them
    Surface {
        /// Such as /dev/sda, or a file with the image of a drive
        drive: Option<String>,
        /// Read samples from all over the drive instead of everything
        #[arg(long)]
        quick: bool,
        #[arg(long)]
        json: bool,
        /// Print the state as it goes, and end when the input closes. For the dashboard.
        #[arg(long, hide = true)]
        feed: bool,
    },
    /// The part of the partition manager that has the rights. For the dashboard
    #[command(hide = true)]
    Partitions {
        #[arg(long)]
        feed: bool,
        #[arg(long)]
        search: Option<String>,
    },
    /// The part of the System page that has the rights. For the dashboard
    #[command(hide = true)]
    Control {
        #[arg(long)]
        work: Option<String>,
    },
    /// How the PC starts, and what is wrong with it. Shows more as root
    Startup {
        #[arg(long)]
        json: bool,
        /// For the dashboard
        #[arg(long, hide = true)]
        look: bool,
        #[arg(long, hide = true)]
        feed: bool,
    },
    /// The partitions of all drives, errors of their file systems and the counters of their life. Shows more as root
    Drives {
        #[arg(long)]
        json: bool,
    },
    /// Ask the system for newer drivers and firmware, without installing any
    Updates {
        #[arg(long)]
        json: bool,
    },
    /// Judge frame times recorded by MangoHud or PresentMon
    Frames {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Send a test message to every phone and chat in the settings
    NotifyTest,
    /// Start the monitor when you sign in
    Autostart {
        #[arg(value_enum, default_value = "status")]
        state: Switch,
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
        /// File to create; its extension picks the format (csv, tsv, json, jsonl, xlsx, md, html)
        output: PathBuf,
    },
    /// Test stability: load the hardware and check every result
    Stress(StressArgs),
    /// Run benchmarks with different settings and compare them
    Bench(BenchArgs),
    /// Run a schedule saved in the dashboard, or list them
    Schedule {
        /// Name of the schedule (default: list all)
        name: Option<String>,
    },
    /// Measure as a project file says: log the sensors, carry out its tests, and save the reports
    Project {
        /// Such as cooling.yaml, exported from the dashboard
        file: PathBuf,
        /// Only tell what is different on this PC
        #[arg(long)]
        check: bool,
    },
    /// Run another program and record the sensors meanwhile
    Watch {
        #[command(flatten)]
        limits: Limits,
        /// Stop the program after this many seconds
        #[arg(long, default_value_t = 86_400)]
        seconds: u64,
        /// The program and its arguments
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Save a report on the whole PC as a web page
    Report {
        /// File to create, such as pc.html
        output: PathBuf,
    },
    /// Offer the monitor to AI programs as an MCP server, over standard input and output
    Mcp(McpArgs),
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

#[derive(Clone, Copy, clap::ValueEnum)]
enum Switch {
    On,
    Off,
    /// Only tell which it is
    Status,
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
    /// Run without a console window (Windows)
    #[arg(long)]
    background: bool,
    /// Stop when standard input closes, so that a program that started this one takes it along
    #[arg(long, hide = true, conflicts_with = "background")]
    stop_with_input: bool,
}

#[derive(clap::Args)]
struct McpArgs {
    /// Address of the running monitor; without one, the sensors are read directly
    #[arg(long, default_value = "http://127.0.0.1:8642")]
    url: String,
    /// Token of the running monitor
    #[arg(long, env = "SYSTEM_MONITOR_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Offer only tools that look, none that start a test or change an alert
    #[arg(long)]
    read_only: bool,
    /// Print the settings entry for a client, and end
    #[arg(long, value_enum, value_name = "SHAPE")]
    print: Option<mcp::Shape>,
    /// Set up a client, and end. Its old settings file is kept beside the new one
    #[arg(long, value_enum, value_name = "CLIENT")]
    install: Option<mcp::Client>,
    /// The client's settings folder, if it is not the usual one
    #[arg(long, requires = "install")]
    folder: Option<PathBuf>,
    /// List the tools and skills, and end
    #[arg(long)]
    list: bool,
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
    /// Logical CPUs to load, such as 0,2,4 (default: all)
    #[arg(long, value_delimiter = ',')]
    cores: Vec<usize>,
    /// Test one core at a time, this many seconds each
    #[arg(long)]
    cycle_seconds: Option<u64>,
    #[arg(long, value_enum, default_value = "steady")]
    load: Load,
    /// RAM or test file size, in MiB
    #[arg(long)]
    memory_mb: Option<u64>,
    /// GPU memory to test, in MiB
    #[arg(long)]
    vram_mb: Option<u64>,
    /// GPU numbers to test together, as listed by `system-monitor stress gpu --list-gpus`
    #[arg(long, value_delimiter = ',')]
    gpu: Vec<usize>,
    /// Folder on the drive to test
    #[arg(long)]
    folder: Option<PathBuf>,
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
    /// Load shapes to compare, such as steady,switch
    #[arg(long, value_enum, value_delimiter = ',')]
    load: Vec<Load>,
    /// Sizes to compare, in MiB: RAM, GPU memory or test file
    #[arg(long, value_delimiter = ',')]
    memory_mb: Vec<u64>,
    /// Folders on the drives to compare
    #[arg(long, value_delimiter = ',')]
    folder: Vec<PathBuf>,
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
        Command::Mcp(m) => {
            if let Some(shape) = m.print {
                writeln!(out, "{}", mcp::entry(shape)?)?;
            } else if let Some(client) = m.install {
                for line in mcp::install(client, m.folder)? {
                    writeln!(out, "{line}")?;
                }
            } else if m.list {
                writeln!(out, "Tools")?;
                for t in TOOLS {
                    writeln!(out, "  {:<13} {}{}", t.name, t.title, if t.changes { " (asks first)" } else { "" })?;
                }
                writeln!(out, "\nSkills")?;
                for (name, text) in SKILLS {
                    writeln!(out, "  {name:<13} {}", about(text))?;
                }
            } else {
                // The answers are written from other threads.
                drop(out);
                mcp::serve(config, &m.url, m.token, m.read_only)?;
            }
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
                std::thread::sleep(Duration::from_millis(hub.interval_ms()));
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
        Command::Health { json } => {
            let hub = started(config, false);
            // Drive health comes from a slower helper, and slowdowns take a while to see.
            eprintln!("Measuring for 25 seconds…");
            std::thread::sleep(Duration::from_secs(25));
            let health = system_monitor::health::check(&hub);
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&health)?)?;
            } else {
                print_health(&mut out, &health)?;
            }
        }
        Command::Space { folder, top, json } => {
            drop(out);
            space(&config, &folder, top, json)?;
        }
        Command::Surface { drive, quick, json, feed } => {
            drop(out);
            return surface(drive, quick, json, feed);
        }
        Command::Partitions { feed, search } => {
            use system_monitor::disks::parts;
            drop(out);
            match search {
                Some(path) => parts::serve_search(&path)?,
                None if feed => parts::serve()?,
                None => anyhow::bail!("use the Disks page to change partitions"),
            }
        }
        Command::Control { work } => {
            drop(out);
            system_monitor::control::serve(work.as_deref())?;
        }
        Command::Startup { json, look, feed } => {
            use system_monitor::disks::startup;
            drop(out);
            if look || feed {
                startup::serve(look)?;
                return Ok(ExitCode::SUCCESS);
            }
            let facts = startup::facts()?;
            let found = startup::findings(&facts);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "facts": facts, "findings": found }))?
                );
            } else {
                for f in &found {
                    println!("{:?}: {}\n    {}", f.level, f.title, f.text);
                }
                println!(
                    "{} found{}",
                    found.len(),
                    if facts.complete { "" } else { ". Run it as root to look into all partitions" }
                );
            }
        }
        Command::Drives { json } => {
            drop(out);
            drives(json)?;
        }
        Command::Updates { json } => {
            eprintln!("Asking the system's update service…");
            let u = system_monitor::updates::check();
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&u)?)?;
            } else {
                for f in &u.updates {
                    print_finding(&mut out, f)?;
                }
                if u.updates.is_empty() {
                    writeln!(out, "No updates are offered.")?;
                }
                for n in &u.notes {
                    writeln!(out, "Note: {n}")?;
                }
            }
        }
        Command::Frames { files, json } => {
            for file in files {
                let bytes = std::fs::read(&file).with_context(|| format!("could not read {}", file.display()))?;
                let f = system_monitor::frames::parse(&String::from_utf8_lossy(&bytes))
                    .with_context(|| file.display().to_string())?;
                if json {
                    writeln!(out, "{}", serde_json::to_string(&f)?)?;
                    continue;
                }
                writeln!(out, "{}  {}", file.display(), f.program.as_deref().unwrap_or(""))?;
                writeln!(out, "  {} frames in {:.0} s", f.frames, f.seconds)?;
                writeln!(
                    out,
                    "  Average {:.1} FPS, 1 % low {:.1}, 0.1 % low {:.1}",
                    f.average_fps, f.low1_fps, f.low01_fps
                )?;
                writeln!(
                    out,
                    "  Frame time {:.1} ms median, {:.1} ms at 99 %, {:.1} ms worst, {} stutters",
                    f.median_ms, f.p99_ms, f.worst_ms, f.stutters
                )?;
                for o in &f.others {
                    writeln!(out, "  {} {:.0} {} average, {:.0} {} highest", o.name, o.mean, o.unit, o.max, o.unit)?;
                }
                for n in &f.notes {
                    writeln!(out, "  {n}")?;
                }
            }
        }
        Command::NotifyTest => {
            ensure!(!config.notify.is_empty(), "the settings file has no [[notify]] entry");
            let mut good = true;
            for (target, error) in system_monitor::notify::Notifier::new(&config.notify).test() {
                good &= error.is_none();
                writeln!(out, "{target}: {}", error.unwrap_or_else(|| "sent".into()))?;
            }
            return Ok(if good { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }
        Command::Autostart { state } => {
            use system_monitor::autostart;
            match state {
                Switch::On => {
                    let place = autostart::turn_on(cli.config.as_deref())?;
                    writeln!(out, "System Monitor will start when you sign in. Set in {place}")?;
                }
                Switch::Off => {
                    autostart::turn_off()?;
                    writeln!(out, "System Monitor will not start by itself.")?;
                }
                Switch::Status => writeln!(out, "{}", if autostart::is_on() { "on" } else { "off" })?,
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
                cores: a.cores,
                cycle_seconds: a.cycle_seconds,
                load: a.load,
                memory_mb: a.memory_mb,
                vram_mb: a.vram_mb,
                gpus: a.gpu,
                folder: a.folder.map(std::path::absolute).transpose()?,
                cpu_limit: a.limits.cpu_limit,
                gpu_limit: a.limits.gpu_limit,
                stop_on_error: !a.keep_going,
                ..Default::default()
            };
            return verdict(&mut out, &run_tests(config, vec![run], Duration::ZERO)?);
        }
        Command::Project { file, check } => {
            let p = project::open(&file)?;
            let hub = Hub::new(config);
            hub.open_project(p.clone(), false)?;
            hub.start();
            hub.watch_network();
            wait_for_polls(&hub, 2);
            let (gpus, hardware) = (stress::gpus().len(), project::hardware());
            // Slow sources, such as sleepy drives, need a moment for their first reading.
            let begin = std::time::Instant::now();
            let said = loop {
                let said = p.differences(&hub.current().1, &hardware, Some(gpus));
                let here: Vec<String> = hub.current().1.into_iter().map(|r| r.id).collect();
                if p.log.sensors.iter().all(|i| here.contains(i)) || begin.elapsed() > Duration::from_secs(15) {
                    break said;
                }
                std::thread::sleep(Duration::from_millis(200));
            };
            for d in &said {
                eprintln!("Different here: {d}");
            }
            if check {
                writeln!(out, "{}: {} differences", p.name, said.len())?;
                return Ok(if said.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            let runner = Runner::new(hub.clone());
            let log = runner.measure()?;
            follow(&runner)?;
            hub.stop_log();
            eprintln!("The log is {}", log.display());
            return verdict(&mut out, &runner.latest());
        }
        Command::Schedule { name: None } => {
            let plans = Runner::new(Hub::new(config)).plans()?;
            ensure!(!plans.is_empty(), "there are no saved schedules; make one on the Tests page");
            for p in plans {
                writeln!(out, "{}", p.name)?;
                for r in p.runs {
                    writeln!(out, "  {:>6} s  {}", r.seconds, r.describe())?;
                }
            }
        }
        Command::Schedule { name: Some(name) } => {
            let plans = Runner::new(Hub::new(config.clone())).plans()?;
            let plan = plans.into_iter().find(|p| p.name == name);
            let plan = plan.with_context(|| format!("there is no schedule named \"{name}\""))?;
            return verdict(&mut out, &run_tests(config, plan.runs, Duration::from_secs(plan.pause))?);
        }
        Command::Watch { limits, seconds, command } => {
            let run = stress::Config {
                test: Test::Monitor,
                seconds,
                cpu_limit: limits.cpu_limit,
                gpu_limit: limits.gpu_limit,
                label: Some(command.join(" ").chars().take(80).collect()),
                command,
                ..Default::default()
            };
            return verdict(&mut out, &run_tests(config, vec![run], Duration::ZERO)?);
        }
        Command::Report { output } => {
            let mut file =
                std::fs::File::create_new(&output).with_context(|| format!("could not create {}", output.display()))?;
            let hub = started(config, false);
            wait_for_polls(&hub, 2);
            let (info, drivers) = (system_monitor::inventory::collect(), system_monitor::drivers::scan());
            file.write_all(system_monitor::report::system(&info, &drivers, &hub.snapshot()).as_bytes())?;
            eprintln!("Saved to {}", output.display());
        }
        Command::Bench(a) => {
            let runs = variants(&a);
            let reports = run_tests(config, runs, Duration::from_secs(a.pause))?;
            deliver(&mut out, &reports, a.format, a.output.as_deref())?;
        }
        Command::Reports { ids, format, output } => {
            let mut reports = Runner::new(Hub::new(config)).saved();
            reports.retain(|r| ids.is_empty() || ids.contains(&r.id));
            ensure!(!reports.is_empty(), "there are no saved runs to compare");
            deliver(&mut out, &reports, format, output.as_deref())?;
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
    // An empty variable is no token.
    let token = s.token.filter(|t| !t.trim().is_empty());
    #[allow(unused_mut)]
    let mut options = Options { address: s.address, port: s.port, token };
    options.validate()?;
    // SAFETY: geteuid has no preconditions.
    #[cfg(unix)]
    if options.token.is_none() && unsafe { libc::geteuid() } == 0 {
        let (token, path) = server::root_token(&config.data_dir).context(
            "running as root needs a token, so that not every user of this PC can use root's rights; \
             it could not be saved, so set SYSTEM_MONITOR_TOKEN",
        )?;
        println!("Running as root, so the dashboard asks for a token. Read it with: sudo cat '{}'", path.display());
        options.token = Some(token);
    }
    #[cfg(windows)]
    if s.background {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let arguments = std::env::args_os().skip(1).filter(|a| a != "--background");
        std::process::Command::new(std::env::current_exe()?)
            .args(arguments)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        return Ok(());
    }
    // Only Windows opens a console for a program like this one.
    let _ = s.background;
    let has_token = options.token.is_some();
    let hub = Hub::new(config);
    hub.keep_history();
    hub.start();
    hub.watch_network();
    system_monitor::mqtt::start(&hub);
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
        let send = Arc::new(std::sync::Mutex::new(Some(send)));
        let stop = move || drop(send.lock().unwrap_or_else(|e| e.into_inner()).take());
        if s.stop_with_input {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                stop();
            });
        }
        ctrlc::set_handler(stop)?;
        server::serve(hub.clone(), options, ready, async { drop(receive.await) }).await
    })?;
    hub.stop();
    if let Some(log) = hub.stop_log() {
        println!("Saved {} rows to {}", log.rows, log.path.display());
    }
    Ok(())
}

fn space(config: &Config, folder: &std::path::Path, top: usize, json: bool) -> Result<()> {
    use std::io::Write;
    use system_monitor::disks::Disks;
    use system_monitor::model::Kind;
    let disks = Arc::new(Disks::new(&config.data_dir, config.history_days > 0));
    disks.start(folder)?;
    let interrupted = interrupt_flag()?;
    while let Some(p) = disks.running() {
        if interrupted.load(Relaxed) {
            disks.stop();
        }
        let seen = p.seen();
        eprint!("\r\x1b[K{} files, {}", seen.files, format_value(Kind::Data, seen.bytes as f64));
        std::thread::sleep(Duration::from_millis(200));
    }
    eprintln!("\r\x1b[K");
    ensure!(!interrupted.load(Relaxed), "stopped");
    let v = disks.latest()?;
    let mut out = std::io::stdout().lock();
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&v)?)?;
        return Ok(());
    }
    let size = |v: &serde_json::Value| format_value(Kind::Data, v.as_f64().unwrap_or(0.0));
    let signed = |v: &serde_json::Value| match v.as_f64().unwrap_or(0.0) {
        n if n < 0.0 => format!("-{}", format_value(Kind::Data, -n)),
        n => format!("+{}", format_value(Kind::Data, n)),
    };
    let word = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    writeln!(out, "{}  {} in {} files", word(&v["path"]), size(&v["size"]), v["files"])?;
    for r in list(&v["rows"]).iter().take(top) {
        let end = if r["folder"] == true { "/" } else { "" };
        writeln!(out, "{:>12}  {}{end}", size(&r["size"]), word(&r["name"]))?;
    }
    writeln!(out, "\nBiggest files")?;
    for f in list(&v["biggest"]).iter().take(top) {
        writeln!(
            out,
            "{:>12}  {}",
            size(&f["size"]),
            std::path::Path::new(&word(&f["at"])).join(word(&f["name"])).display()
        )?;
    }
    if let Some(since) = v["since"].as_i64().and_then(chrono::DateTime::from_timestamp_millis) {
        writeln!(out, "\nChanged since {}", since.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"))?;
        for a in list(&v["areas"]).iter().take(top) {
            let at = word(&a["at"]);
            writeln!(out, "{:>12}  {}", signed(&a["bytes"]), if at.is_empty() { ".".into() } else { at })?;
        }
    }
    if v["denied"]["count"] != 0 {
        writeln!(out, "\nNote: {} folders could not be read.", v["denied"]["count"])?;
    }
    Ok(())
}

fn drives(json: bool) -> Result<()> {
    use std::io::Write;
    use system_monitor::disks::drive;
    let all = drive::reports()?;
    let mut out = std::io::stdout().lock();
    if json {
        writeln!(out, "{}", serde_json::to_string(&all)?)?;
        return Ok(());
    }
    for (r, l) in all.iter().zip(drive::layouts()?) {
        writeln!(out, "{} {}", r.path, r.model)?;
        for p in &l.parts {
            let check = p.uuid.as_ref().and_then(|id| r.file_systems.iter().find(|(i, _)| i == id));
            let fs = p.fs.as_deref().unwrap_or("-");
            writeln!(out, "  {:<12} {:<8} {}", p.name, fs, check.map_or("", |(_, c)| c.text.as_str()))?;
        }
        let (groups, worries) = drive::life(&r.smart);
        for w in r.problem.iter().chain(&worries) {
            writeln!(out, "  ! {w}")?;
        }
        for (k, v) in groups.iter().flat_map(|g| &g.rows) {
            writeln!(out, "  {k:<40} {v}")?;
        }
    }
    Ok(())
}

fn surface(drive: Option<String>, quick: bool, json: bool, feed: bool) -> Result<ExitCode> {
    use std::io::Write;
    use system_monitor::disks::surface::{self, Check, State};
    use system_monitor::model::Kind;
    let size = |v: u64| format_value(Kind::Data, v as f64);
    let Some(drive) = drive else {
        let drives = surface::drives();
        if json {
            println!("{}", serde_json::to_string_pretty(&drives)?);
            return Ok(ExitCode::SUCCESS);
        }
        let mut out = std::io::stdout().lock();
        for d in &drives {
            writeln!(out, "{:<22} {:>11}  {}", d.path, size(d.size), d.name)?;
        }
        return Ok(ExitCode::SUCCESS);
    };
    let drive = surface::find(&drive)?;
    let stop = if feed { Arc::new(AtomicBool::new(false)) } else { interrupt_flag()? };
    if feed {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            stop.store(true, Relaxed);
        });
    }
    let check = surface::check(&drive, quick, &stop, &mut |c: &Check| {
        if feed {
            let line = serde_json::to_string(c).unwrap_or_default();
            let mut out = std::io::stdout().lock();
            if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                stop.store(true, Relaxed);
            }
        } else {
            let pace = size((c.done as f64 / c.seconds.max(0.001)) as u64);
            eprint!("\r\x1b[K{} of {}, {pace}/s, {} unreadable", size(c.done), size(c.total), size(c.bad_bytes));
        }
    });
    if feed {
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!();
    if json {
        println!("{}", serde_json::to_string_pretty(&check)?);
    } else {
        for (at, length) in &check.bad {
            println!("Cannot read {} at byte {at}", size(*length));
        }
        println!("{} blocks were slow, the longest took {} ms.", check.slow, check.slowest_ms);
        match (&check.error, check.state) {
            (Some(e), _) => println!("Not finished: {e}"),
            (_, State::Stopped) => println!("Stopped early."),
            _ if check.bad_bytes > 0 => println!("{} cannot be read. Back up this drive now.", size(check.bad_bytes)),
            _ if quick => println!("All samples could be read."),
            _ => println!("The whole drive can be read."),
        }
    }
    let good = check.state == State::Finished && check.bad_bytes == 0;
    Ok(if good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn record(config: Config, seconds: u64, sensors: &[String], output: &std::path::Path) -> Result<()> {
    let extension = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let format = <Format as clap::ValueEnum>::from_str(&extension, true).map_err(|_| {
        anyhow::anyhow!("\"{extension}\" is not a known format; use csv, tsv, json, jsonl, xlsx, md or html")
    })?;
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
    let base = stress::Config {
        test: a.test,
        seconds: a.seconds,
        cpu_limit: a.limits.cpu_limit,
        gpu_limit: a.limits.gpu_limit,
        ..Default::default()
    };
    let mut out = vec![base.clone()];
    /// Replace every run by one run per value; leave them alone when there are none.
    fn vary<T: Clone>(out: &mut Vec<stress::Config>, values: &[T], used: bool, set: impl Fn(&mut stress::Config, T)) {
        if used && !values.is_empty() {
            let old = std::mem::take(out);
            for (run, v) in old.iter().flat_map(|r| values.iter().map(move |v| (r, v))) {
                let mut run = run.clone();
                set(&mut run, v.clone());
                out.push(run);
            }
        }
    }
    let only_vram = a.test == Test::Vram;
    vary(&mut out, &a.threads, base.uses_threads(), |r, t| r.threads = Some(t));
    vary(&mut out, &a.simd, base.uses_simd(), |r, s| r.simd = s);
    vary(&mut out, &a.load, true, |r, l| r.load = l);
    vary(&mut out, &a.memory_mb, true, |r, m| if only_vram { r.vram_mb = Some(m) } else { r.memory_mb = Some(m) });
    vary(&mut out, &a.gpu, base.uses_gpu(), |r, g| r.gpus = vec![g]);
    vary(&mut out, &a.folder, a.test == Test::Storage, |r, f| r.folder = Some(f));
    out
}

/// Print the reports; the exit code says whether everything passed.
fn verdict(out: &mut impl std::io::Write, reports: &[stress::Report]) -> Result<ExitCode> {
    for r in reports {
        print_report(out, r)?;
    }
    let good = !reports.is_empty() && reports.iter().all(|r| r.outcome == Outcome::Passed);
    Ok(if good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn run_tests(config: Config, runs: Vec<stress::Config>, pause: Duration) -> Result<Vec<stress::Report>> {
    let hub = started(config, true);
    let runner = Runner::new(hub);
    runner.start(runs, pause)?;
    follow(&runner)?;
    Ok(runner.latest())
}

/// Show how far the tests are, until they end. Ctrl+C stops them.
fn follow(runner: &Runner) -> Result<()> {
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
    Ok(())
}

fn deliver(
    out: &mut impl std::io::Write,
    reports: &[stress::Report],
    format: Format,
    output: Option<&std::path::Path>,
) -> Result<()> {
    let bytes = match format {
        Format::Html => system_monitor::report::runs(reports).into_bytes(),
        f => export::comparison(reports).write(f)?,
    };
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

fn print_finding(out: &mut impl std::io::Write, f: &system_monitor::drivers::Finding) -> Result<()> {
    writeln!(out, "  {:<10} {}\n             {}", status_word(f.status), f.title, f.detail)?;
    for fix in &f.fixes {
        writeln!(out, "             Fix: {} {}", fix.text, fix.command.as_deref().unwrap_or(""))?;
    }
    Ok(())
}

fn print_health(out: &mut impl std::io::Write, h: &system_monitor::health::Health) -> Result<()> {
    let parts = [("Drives", &h.drives), ("Speed", &h.slowdowns), ("Setup", &h.setup), ("Services", &h.services)];
    for (title, list) in parts {
        if !list.is_empty() {
            writeln!(out, "{title}")?;
        }
        for f in list {
            print_finding(out, f)?;
        }
    }
    writeln!(out, "Last {} days", system_monitor::incidents::DAYS)?;
    for i in &h.incidents {
        let time = export::local(i.time).format("%Y-%m-%d %H:%M");
        let times = if i.count > 1 { format!(" ({} times)", i.count) } else { String::new() };
        writeln!(out, "  {time}  {}{times}", i.title)?;
        if !i.detail.is_empty() {
            writeln!(out, "                    {}", i.detail)?;
        }
    }
    for n in &h.notes {
        writeln!(out, "Note: {n}")?;
    }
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
    for h in &r.hardware {
        writeln!(out, "  Hardware error: {h}")?;
    }
    Ok(())
}
