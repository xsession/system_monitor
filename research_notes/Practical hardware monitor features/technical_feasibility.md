# Technical feasibility of candidate features

Checked 27 December 2026. Release dates and licences come from the GitHub and crates.io APIs on that day.

**How to read this.** "Cited findings" are what a source states. "Code" means read directly in this repository or in the pinned dependency. "Inferences" are my own judgement, including every size estimate. Nothing here was tested on Windows or macOS.

**Sizes:** small = days, one module, no new kind of dependency. Medium = one to three weeks, or new per-OS code. Large = more than that, or lasting maintenance.

## Which are low effort and robust, which need a driver, administrator rights or a native toolchain, and which should be avoided?

### Takeaway
The best value for effort is per-process GPU use (the pinned `sysinfo` already contains it), persistent history, ntfy/webhook alerts, start at login, an installable local dashboard, and frame times read from existing tools. Avoid shipping or loading a kernel driver, WinRing0, writing motherboard fan speeds, injected overlays and self-signed TLS.

### Summary table (sizes and verdicts are inference; evidence is in the sections below)

| Candidate | OS | Rights | Extra toolchain or driver | Size | Verdict |
| --- | --- | --- | --- | --- | --- |
| Per-process GPU use and memory via `sysinfo` | Win, Linux (AMD, i915), macOS | None for own processes | None | Small | Do first |
| Per-process NVIDIA use via NVML | Linux; Windows without memory | None stated | None | Small | Do |
| Per-process disk I/O | All | None for own processes | None | Small | Do |
| "What was running when it got hot" | All | None | None | Small to medium | Do; correlation only |
| Per-process network | Differs per OS | Usually elevated | ETW, eBPF or private API | Large | Avoid for now |
| Persistent history, own file format | All | None | None | Medium | Do |
| Persistent history, SQLite | All | None | C compiler | Medium | Good alternative |
| Webhook and ntfy over plain HTTP | All | None | None | Small | Do |
| HTTPS notifications | All | None | C compiler | Small, plus build work | Do, as a feature |
| MQTT with Home Assistant discovery | All | None | None without TLS | Medium | Do, second wave |
| E-mail | All | None | TLS | Medium | Avoid; use ntfy or `alert_command` |
| Start at login | All | None | None | Small | Do |
| systemd unit | Linux | User unit: none | None | Small | Do |
| Windows service | Windows | Administrator to install | None | Medium | Later |
| Tray icon | Win, macOS, Linux | None | None with `ksni` | Medium | Second wave |
| Installable web app on localhost | Chromium, Safari | None | None | Small | Do |
| Built-in TLS | All | None | C compiler | Medium to large | Avoid; document a proxy or VPN |
| MangoHud log import | Linux | None | MangoHud installed | Small | Do |
| PresentMon as an external program | Windows | Performance Log Users or administrator | PresentMon installed | Medium | Do, optional |
| PresentMon service API | Windows | Service installed | C DLL loaded at run time | Medium | Later |
| RTSS shared memory, read only | Windows | Unverified | RTSS installed | Medium | Optional |
| Own in-game overlay | Windows, Linux | Differs | Graphics code | Large | Avoid |
| Windows board sensors through LibreHardwareMonitor | Windows | Administrator (in that program) | Its driver | Already done | Keep |
| Own PawnIO client | Windows | Administrator | User installs PawnIO | Large | Avoid |
| WinRing0 | Windows | Administrator | Vulnerable driver | - | Never |
| Fan control on Linux (hwmon) | Linux | Root | None | Small to write, large to make safe | Avoid |
| Intel and AMD NPU load on Linux | Linux | Intel: read-only sysfs | None | Small | Do |
| NPU stress test | - | - | Vendor runtime | Large | Avoid |
| AMD GPU on Windows (ADLX) | Windows | Unverified | C interface, no mature crate | Medium to large | Later |
| Intel GPU on Windows (Level Zero Sysman) | Windows | Administrator | C interface | Medium | Avoid; LibreHardwareMonitor covers part |
| Apple Silicon power (`macmon`) | macOS | None | None | Small to medium | Later, label experimental |
| Terminal interface (`ratatui`) | All | None | None | Medium | Second wave |

### Inferences
- Suggested order: (1) GPU and disk columns for processes; (2) start at login, web manifest, webhook/ntfy; (3) persistent history with process snapshots; (4) MangoHud and PresentMon; (5) MQTT, tray, terminal interface, NPU load.
- Most "avoid" verdicts share one cause: writing to hardware, or shipping code that must be signed or that anti-cheat software inspects.

### Gaps
- No Windows or macOS machine was available, so rights and counter behaviour there rest on documentation and source code.

## What already exists in the code?

### Takeaway
The provider design makes new read-only sources cheap. History is memory-only, processes carry only CPU and memory, and there is no outgoing TLS.

### Cited Findings (code)
- A source implements the `Provider` trait; `Background` runs slow sources on their own thread — `src/providers/mod.rs`.
- `ProcessInfo` holds only `pid`, `name`, `cpu` and `memory`. Processes refresh every 3 seconds, and the 30 busiest and 30 largest are kept — `src/providers/mod.rs`, `src/providers/system.rs`.
- History is one in-memory `VecDeque<f32>` per sensor: 3,600 readings by default, 86,400 at most, lost on exit — `src/hub.rs`, `src/config.rs`.
- Alerts go to the dashboard, to browser notifications while it is open, and to `alert_command` — `src/hub.rs`, `web/app.js`, `docs/alerts.md`.
- Remotes must start with `http://`. Listening beyond loopback requires a token of at least 8 characters. A Prometheus endpoint exists — `src/config.rs`, `src/server.rs`.
- Linux `pwm` values are read but never written — `src/providers/linux.rs`.
- Releases are built natively on Windows, Linux and macOS runners, with an extra Mac target; Android uses `cargo-ndk` — `.github/workflows/`.
- `rust-version` is 1.89 and the local Linux release binary is 12.6 MB — `Cargo.toml`, `target/release`.

### Inferences
- `Hub::ingest` is the one place where history storage, MQTT and process snapshots would attach.
- `Hub::notify` is the one place for ntfy and webhooks. It is called on the polling thread, so network calls must be handed to another thread.

### Gaps
- None that matter here.

## Frame rate, frame time and in-game overlays: how feasible?

### Takeaway
Reading results from PresentMon and MangoHud is practical. Drawing inside games is not worth it.

### Cited Findings
**PresentMon (Windows)**
- MIT licence; version 2.6.1 was released 4 December 2026 — [release](https://github.com/GameTechDev/PresentMon/releases)
- It traces CPU, GPU and display frame durations and latencies for DirectX, OpenGL and Vulkan, using Windows event tracing (ETW) — [README](https://github.com/GameTechDev/PresentMon/blob/main/README.md)
- The user must be in the "Performance Log Users" group, otherwise starting fails with access denied. Joining needs an administrator and signing in again — [README](https://github.com/GameTechDev/PresentMon/blob/main/README.md)
- Without administrator rights, short-lived processes and those of other accounts show as unknown and cannot be targeted by name — [README](https://github.com/GameTechDev/PresentMon/blob/main/README.md)
- OpenGL and Vulkan programs are less instrumented, so CPU frame time may be slightly less accurate — [README](https://github.com/GameTechDev/PresentMon/blob/main/README.md)
- The console program has `--output_stdout`, `--process_name` and `--terminate_on_proc_exit` — [console README](https://github.com/GameTechDev/PresentMon/blob/main/README-ConsoleApplication.md)
- The service adds GPU power, temperature and use. Clients should load the installed `PresentMonAPI2.dll` at run time; shipping their own copy is not guaranteed to match — [service README](https://github.com/GameTechDev/PresentMon/blob/main/README-Service.md)
- PresentMon's own app already has a real-time overlay — [capture application README](https://github.com/GameTechDev/PresentMon/blob/main/README-CaptureApplication.md)

**MangoHud (Linux)**
- MIT licence; version 0.8.4 was released 27 May 2026 — [releases](https://github.com/flightlessmango/MangoHud/releases)
- Logging needs `output_folder`. It is toggled with Left Shift+F2 or started by `autostart_log` — [README](https://github.com/flightlessmango/MangoHud/blob/master/README.md)
- The CSV has a system header, then `fps`, `frametime`, loads, temperatures, clocks, memory, power and `elapsed` in nanoseconds — [logging.cpp](https://github.com/flightlessmango/MangoHud/blob/master/src/logging.cpp)
- A control socket accepts a `logging` command — [control.cpp](https://github.com/flightlessmango/MangoHud/blob/master/src/control.cpp)

**RTSS (Windows)**
- Freeware. It gives frame rate and frame time to client programs and lets them draw text in its overlay. Version 7.3.7 is dated 30 September 2025 — [Guru3D](https://www.guru3d.com/download/rtss-rivatuner-statistics-server-download)
- Its overlay has been blocked by an anti-cheat system in at least one game (November 2016, older than two years) — [Guru3D](https://www.guru3d.com/news-story/update-watch-dogs-2-anti-cheat-system-blocks-rtss-overlay-software.html)

### Inferences
- MangoHud log import: small. The format is simple, but columns could change, so read them by header name.
- PresentMon: medium. Start the user's installed copy and read its output, as `smartctl` is used now. This avoids both bundling and event-tracing code. Match columns by name.
- Frame times need their own storage. A 1-second polling history would hide stutter. Store average, 1 % low and 99th percentile per interval, plus raw frames for a short recording.
- RTSS text output would be an easy way to show sensors in games without drawing code. It is closed source, and its shared-memory layout needs checking.

### Gaps
- No official RTSS SDK licence text or anti-cheat statement was found.
- No measured cost of PresentMon on this program's use was found.

## Motherboard and CPU sensors on Windows without LibreHardwareMonitor: how feasible?

### Takeaway
Technically possible through PawnIO, but it means rewriting the chip support that LibreHardwareMonitor maintains. Keep reading LibreHardwareMonitor and never use WinRing0.

### Cited Findings
**WinRing0**
- Microsoft says its Defender detection of WinRing0 is valid, because the driver is a known vulnerability, CVE-2020-14979. It does not recommend the exclusion workaround — [Microsoft Support](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0)
- The Windows vulnerable driver blocklist is on by default since the Windows 11 2022 Update — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/microsoft-recommended-driver-block-rules)

**PawnIO**
- The driver source is GPL-2.0 or later, with an exception for programs that talk to it only through device control calls — [README](https://github.com/namazso/PawnIO/blob/master/README.md)
- The official binary is proprietary, but its installer may be redistributed. The library is LGPL-2.1. The author recommends sending users to pawnio.eu — [module wiki](https://github.com/namazso/PawnIO.Modules/wiki/Using-PawnIO-Modules)
- The official driver only runs modules merged into the official repository and signed there — [contribution rules](https://github.com/namazso/PawnIO.Modules/wiki/Contribution-guidelines)
- Modules exist for Intel and AMD registers, Ryzen SMU, Super I/O chips and embedded controllers. Release 0.2.12 is dated 17 November 2026 — [modules](https://github.com/namazso/PawnIO.Modules/releases)
- Setup 2.2.0 is the newest installer. The project says the device can be opened to non-administrators but advises against it — [setup releases](https://github.com/namazso/PawnIO.Setup/releases)
- FACEIT anti-cheat blocked it in September 2025 because of its signing certificate — [issue](https://github.com/namazso/PawnIO.Setup/issues/1). FanControl says version 2.1.0 fixed this — [FanControl README](https://github.com/Rem0o/FanControl.Releases/blob/master/README.md). FACEIT's help article, as summarised by a search, still advised avoiding it, so the sources conflict — [FACEIT](https://support.faceit.com/hc/en-us/articles/360014237259--Forbidden-driver-error-message-and-blocked-drivers)

**LibreHardwareMonitor**
- MPL-2.0; the last stable release found is 0.9.6 of 14 February 2026, with commits on 27 December 2026 — [repository](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
- Its development README now offers two drivers: PawnIO and a new one named HAWK — [README](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/master/README.md)
- HAWK is MPL-2.0 and embedded in a .NET package. Its author says trusted releases need a costly EV certificate, and its signing guide uses Microsoft attestation signing — [README](https://github.com/Blacktempel/BlackSharp.Driver/blob/master/README.md), [signing guide](https://github.com/Blacktempel/BlackSharp.Driver/blob/master/HAWK/AttestationSigning.md)

**Energy without a driver of our own**
- Windows 10 and later define an Energy Meter Interface that programs can query for accumulated energy, if the PC has a driver that provides it — [Microsoft Learn, page dated December 2021, older than two years](https://learn.microsoft.com/en-us/windows-hardware/drivers/powermeter/energy-meter-interface)

### Inferences
- A PawnIO client is large. The calls are few, but each Super I/O chip and board needs its own register map, scaling and labels, plus locking so two monitors do not disturb each other.
- HAWK is only weeks old in public (its releases page spans December 2026, with 4 stars). Do not build on it. If the next LibreHardwareMonitor release uses it, users' setup instructions may change, while the web interface read here may not.
- Cheap improvements to the current route: detect whether LibreHardwareMonitor or PawnIO is missing and say what to do, and support its optional basic authentication.
- The Energy Meter Interface is worth a small probe on real PCs, because it could give CPU power without a driver.

### Gaps
- I could not confirm which PCs expose CPU power through the Energy Meter Interface, or what rights it needs.
- Whether other anti-cheat systems (Vanguard, BattlEye) block PawnIO was not confirmed.

## Fan control: how feasible and how risky?

### Takeaway
Writing a fan speed is easy; failing safely is hard. It should stay out, or at most be limited to handing control back to automatic mode.

### Cited Findings
- On Linux, `pwmN` takes 0 to 255. `pwmN_enable` is 0 for full speed, 1 for manual and 2 or higher for automatic, whose meaning depends on the chip — [kernel ABI](https://www.kernel.org/doc/Documentation/ABI/testing/sysfs-class-hwmon)
- The lm-sensors documentation warns about the risk of burning the CPU and faster wear. It also covers fans that stop unexpectedly and need a higher speed to restart (old document) — [fancontrol](https://github.com/lm-sensors/lm-sensors/blob/master/doc/fancontrol.txt)
- NVML can set NVIDIA fan speed. The Rust wrapper warns that this switches to manual, that the caller must then watch the temperature, and that a low value can burn the GPU. A call restores the default — [nvml-wrapper](https://docs.rs/nvml-wrapper/latest/nvml_wrapper/device/struct.Device.html)
- LibreHardwareMonitor's web server already accepts requests that set a control or return it to default — [HttpServer.cs](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/master/LibreHardwareMonitor.Windows.Forms/Utilities/HttpServer.cs)
- FanControl for Windows is actively released (V291, 24 December 2026) but closed source — [README](https://github.com/Rem0o/FanControl.Releases/blob/master/README.md)

### Inferences
- The main hazard is what happens after the program crashes, is killed or the PC sleeps: a manual value stays in the chip. A clean-exit handler does not cover a kill or a kernel crash, so a separate watchdog process would be needed.
- This program also runs stress tests and has a network API. Remote fan writes combined with stress tests are an unusually bad pairing.
- Dedicated tools already do this. A link to them, plus alerts for "fan stopped while hot", gives most of the benefit at no risk. That alert needs a rule that combines two sensors, which the present rules cannot express.

### Gaps
- No statistics on hardware damage from software fan control were found.

## Per-process GPU, memory, disk, network and energy, and heat correlation: how feasible?

### Takeaway
GPU and disk figures are nearly free with the pinned `sysinfo`. Network and energy per process are not available in a simple, uniform way.

### Cited Findings
**GPU through `sysinfo` 0.40 (MIT, already a dependency)**
- `Process::gpu_usage` and `Process::gpu_memory` were added in 0.40.0 and return `None` where unsupported. The memory figure is not necessarily video memory — [docs](https://docs.rs/sysinfo/0.40.0/sysinfo/struct.Process.html)
- Code: the lock file has 0.40.5 and `gpu` is one of its default features, so it is already compiled in. Only the refresh options and `ProcessInfo` need changing.
- Code: on Windows it adds up the counters `GPU Engine(pid_…)\Utilization Percentage` and `GPU Process Memory(pid_…)\Local Usage`.
- Code: on Linux it reads the kernel's per-file statistics, but only keys ending in `ns`.
- Code: on Linux it reports 0 %, not "unknown", when it finds no GPU time.
- The kernel documents those keys, and warns not to count one client twice — [DRM usage stats](https://www.kernel.org/doc/Documentation/gpu/drm-usage-stats.rst)
- Intel's newer `xe` driver reports cycles instead of nanoseconds — [xe docs](https://www.kernel.org/doc/html/latest/gpu/xe/xe-drm-usage-stats.html)
- Microsoft says Task Manager shows the busiest engine, not a sum, and needs a WDDM 2.0 driver (2017, older than two years) — [DirectX blog](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/)

**NVIDIA through NVML**
- `nvmlDeviceGetProcessUtilization` returns a sample per process with recent use, for Maxwell and newer, but not on GPUs split with MIG — [nvml.h](https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h)
- The pinned wrapper exposes it as `process_utilization_stats`, plus lists of graphics and compute processes — [nvml-wrapper](https://docs.rs/nvml-wrapper/latest/nvml_wrapper/device/struct.Device.html)
- On Windows, memory per process is not available through NVML, because Windows manages it — [nvml.h](https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h)
- An NVIDIA developer has said per-process use is not accurate — [NVIDIA forum](https://forums.developer.nvidia.com/t/questions-on-per-process-gpu-utilization/265460/1)

**Disk**
- `Process::disk_usage` exists. On Windows it counts all I/O, not only disk, and cached access may not show — [docs](https://docs.rs/sysinfo/0.40.0/sysinfo/struct.Process.html)
- On Linux, `write_bytes` counts when pages are dirtied, so deleted temporary files still count — [kernel docs](https://www.kernel.org/doc/Documentation/filesystems/proc.rst)

**Network**
- On Windows, the per-connection statistics must first be switched on by an administrator — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/api/iphlpapi/nf-iphlpapi-getpertcpconnectionestats)
- The Rust event-tracing crate `ferrisetw` (1.2.1, 26 December 2026, MIT or Apache-2.0) says starting a session may need elevation — [README](https://github.com/n4r1b/ferrisetw/blob/master/README.md)

**Energy**
- macOS `powermetrics` has a per-process "energy impact", called a rough proxy. Its power values are estimates and should not be compared between devices — [manual](https://keith.github.io/xcode-man-pages/powermetrics.1.html)
- Apple's kernel headers include a per-process energy field in nanojoules — [resource.h](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/resource.h)
- `macmon` shows power per process, but its GPU share is an estimate, and CPU energy of other users' processes needs root — [macmon README](https://github.com/vladkens/macmon/blob/main/readme.md)

### Inferences
- Add GPU, GPU memory, disk read and disk write columns: small. Show "not available" where the source is unsupported. In particular, do not show the Linux 0 % for NVIDIA's own driver or Intel `xe`.
- A summed figure can exceed 100 % and differ from Task Manager. Say so, or show the busiest engine.
- Walking every process's open files on Linux costs time. Measure it, keep the 3-second interval, and skip it when no one is looking and no history is kept.
- Other users' processes need root on Linux. A partial list should say so.
- Heat correlation: record the top few processes every 10 to 60 seconds, and always when an alert is raised. Attach that list to the alert event. This answers "what was running" without claiming cause. Temperature lags load by seconds to minutes, so compare against the preceding minutes, and prefer power over temperature.
- Energy per program could be estimated as package power times share of CPU time. It ignores idle power and differing core types, so label it an estimate.

### Gaps
- The cost of the `sysinfo` GPU refresh was not measured.
- No simple unprivileged source for network use per process was found on any OS.

## Persistent history with downsampling: how feasible?

### Takeaway
A clear win at medium effort. A plain append-only file fits this data and keeps the build pure Rust; SQLite is the safer choice if ad-hoc queries matter.

### Cited Findings
- `rusqlite` 0.44.0 (10 December 2026, MIT) needs Rust 1.89. Its `bundled` feature compiles SQLite in, and is suggested where linking is hard, such as Windows — [README](https://github.com/rusqlite/rusqlite/blob/master/README.md)
- SQLite's write-ahead log lets readers and a writer work together, but does not work on network file systems — [SQLite](https://www.sqlite.org/wal.html)
- `redb` 5.0.1 (2 December 2026, MIT or Apache-2.0) is pure Rust, crash-safe, and calls its file format stable — [README](https://github.com/cberner/redb/blob/master/README.md). It needs Rust 1.90 — [crates.io](https://crates.io/crates/redb)
- In redb's own benchmark, its file was 4.00 GiB before compaction and 651 MiB after; SQLite's was 1.10 GiB and 562 MiB — [README](https://github.com/cberner/redb/blob/master/README.md)

### Inferences
Storage arithmetic for 200 sensors, 4-byte values, without compression or overhead:

| Resolution | Values kept | Size |
| --- | --- | --- |
| 1 second | value | 69 MB per day |
| 1 minute | lowest, average, highest | 3.5 MB per day |
| 15 minutes | lowest, average, highest | 84 MB per year |

- One sensible default is 1-second data in memory as now, 1-minute data for 30 days (about 104 MB) and 15-minute data for a year. A user-set size limit should override this.
- Keep lowest and highest with the average. Averages alone hide the spikes people look for.
- Own format: one file per day per resolution, each with a header of sensor ids, fixed-size records and a checksum. Deleting old days is then just deleting files, and a cut-off last record is ignored on reading.
- Needed whichever store is chosen: batched writes (once a minute, to spare drives), handling clock changes and sleep gaps, tolerance for changed sensor ids, a lock against two running copies, and a clear "delete history" action. Process names are private data, so make recording them a setting.
- `redb` offers less here: no queries, a higher Rust version and larger uncompacted files.

### Gaps
- None of the stores was benchmarked with this workload.

## Tray icon, start at login and services: how feasible?

### Takeaway
Start at login is small and safe. The tray icon is medium because of event loops and Linux desktops. A Windows service gives the least for its effort.

### Cited Findings
**Tray**
- `tray-icon` 0.29.0 (23 December 2026, MIT or Apache-2.0) supports Windows, macOS and Linux — [README](https://github.com/tauri-apps/tray-icon/blob/dev/README.md). It needs Rust 1.92 — [crates.io](https://crates.io/crates/tray-icon)
- Windows needs an event loop on the tray's thread, and macOS needs it on the main thread. The default Linux backend needs GTK 3 and AppIndicator, while the `ksni` backend does not — [README](https://github.com/tauri-apps/tray-icon/blob/dev/README.md)
- GNOME has an extension that adds such icons — [GNOME Extensions](https://extensions.gnome.org/extension/615/appindicator-support/)

**Start at login and services**
- Windows: programs named in the user's or the machine's `Run` registry key start at each sign-in — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/setupapi/run-and-runonce-registry-keys)
- Linux: a `.desktop` file in an autostart folder starts after sign-in — [autostart specification](https://specifications.freedesktop.org/autostart-spec/latest/)
- systemd user services can run from boot without a sign-in when lingering is enabled — [loginctl](https://www.freedesktop.org/software/systemd/man/latest/loginctl.html)
- macOS: agents in a user's `Library/LaunchAgents` start at sign-in (archived Apple document, older than two years) — [Apple](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingLaunchdJobs.html)
- Windows services run in session 0 and cannot show an interface to the user — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/services/interactive-services)
- `windows-service` 0.8.1 (8 May 2026, MIT or Apache-2.0) covers running and managing a service — [README](https://github.com/mullvad/windows-service-rs/blob/main/README.md)

### Inferences
- Start at login can be a command such as `autostart on|off` that writes one file or one registry value. No new crate is needed.
- A service and a tray icon must be two processes, because a service cannot draw one. The service would also use another account's settings folder, as already happens with `sudo`.
- Ship a systemd unit for headless PCs. Running as root exposes the network API with root rights, so keep it on loopback or drop rights.
- The tray needs the program's main thread on macOS, which means rearranging start-up around the async server. Use the `ksni` backend on Linux so packages gain no GTK dependency.
- `tray-icon` would raise the project's minimum Rust version from 1.89 to 1.92.

### Gaps
- Behaviour on current GNOME without the extension was not tested.

## Notifications, MQTT and the cost of TLS: how feasible?

### Takeaway
Plain-HTTP webhooks and self-hosted ntfy fit the current HTTP client with no new dependency. HTTPS is modest in size but brings a C compiler into every build. MQTT discovery is worthwhile for Home Assistant users.

### Cited Findings
**ntfy**
- A message is a POST; the JSON form needs only `topic`, and priority runs from 1 to 5. The free server allows 250 messages and 5 e-mails a day — [publishing docs](https://docs.ntfy.sh/publish/)
- The server is Apache-2.0 or GPL-2.0 and actively released (2.39.0, 22 December 2026) — [repository](https://github.com/binwiederhier/ntfy). It can listen on plain HTTP — [configuration](https://docs.ntfy.sh/config/)

**TLS in Rust**
- `ureq` offers `rustls` (default provider `aws-lc-rs`), `native-tls`, and a no-provider option that allows `ring`. The no-provider option is marked unstable — [ureq README](https://github.com/algesten/ureq/blob/main/README.md)
- The rustls project says `aws-lc-rs` can be harder to build on some platforms, while `ring` is easier but lacks post-quantum algorithms — [rustls README](https://github.com/rustls/rustls/blob/main/README.md)
- `ring` needs a C toolchain, and for cross-compiling usually a sysroot. Windows on ARM also needs clang — [BUILDING](https://github.com/briansmith/ring/blob/main/BUILDING.md)
- `aws-lc-rs` needs a C compiler but not CMake for normal builds. On 64-bit Windows it recommends the NASM assembler, avoidable with prebuilt objects — [requirements](https://aws.github.io/aws-lc-rs/requirements/index.html), [Windows](https://aws.github.io/aws-lc-rs/requirements/windows.html)

**Own measurement** (Linux x86-64, Rust 1.99.1, thin LTO, stripped, in a scratch folder outside this repository)

| Minimal `ureq` 3.4.2 program | Size |
| --- | --- |
| No TLS | 0.83 MB |
| rustls + ring + system certificates | 2.54 MB |

**MQTT**
- `rumqttc` 0.25.1 (Apache-2.0) dates from 21 November 2025, and TLS is an optional default feature — [Cargo.toml](https://github.com/bytebeamio/rumqtt/blob/main/rumqttc/Cargo.toml)
- That version asks for `rustls-webpki` 0.102 when TLS is on. The advisory database lists several certificate flaws for 0.102.8 that are fixed only in 0.103 — [OSV](https://osv.dev/list?q=rustls-webpki&ecosystem=crates.io), [RUSTSEC-2026-0049](https://rustsec.org/advisories/RUSTSEC-2026-0049.html)
- Home Assistant recommends device discovery: one message that lists all components. Each needs a unique id, and origin details are required — [MQTT integration](https://www.home-assistant.io/integrations/mqtt/#mqtt-discovery)
- It recommends sending discovery again when Home Assistant announces itself, rather than relying on retained messages — [MQTT integration](https://www.home-assistant.io/integrations/mqtt/#mqtt-discovery)
- `expire_after` marks a silent sensor unavailable, and retaining sensor values is discouraged — [MQTT sensor](https://www.home-assistant.io/integrations/sensor.mqtt/)

**E-mail**
- `lettre` 0.11.27 (27 December 2026, MIT) is maintained — [repository](https://github.com/lettre/lettre)

### Inferences
- TLS adds about 1.7 MB, roughly 14 % on the 12.6 MB binary. Real growth in this program may differ.
- Release builds already run natively on each OS, so a C compiler is present there. The risk is in Android builds and for people who build from source. Make TLS a feature that can be switched off.
- Webhook and ntfy over HTTP: small. Limit how often alerts are sent, retry a little, and run outside the polling thread. Keep targets and tokens in the settings file, not in the dashboard, for the same reason `alert_command` is kept there: otherwise a dashboard user could make the PC send requests to any address.
- MQTT: medium. Start without TLS, for a broker on the home network. Send a chosen set of sensors at 10 to 60 seconds, because hundreds of per-thread sensors would flood Home Assistant. Read-only: no commands over MQTT.
- Home Assistant can also poll the existing JSON API through its [REST integration](https://www.home-assistant.io/integrations/rest/). A documented example is the zero-code first step.
- E-mail: avoid. It needs stored passwords, TLS and support for odd mail servers, while ntfy and `alert_command` already reach the user.

### Gaps
- `aws-lc-rs` and `native-tls` sizes were not measured (packages were not in the local cache).
- `rumqttc` maintenance beyond its last release and a push in May 2026 was not examined.

## TLS, remote access and an installable dashboard: how feasible?

### Takeaway
Making the local dashboard installable is small. For other devices, documenting a VPN or reverse proxy beats building TLS in.

### Cited Findings
- Chromium browsers need a manifest with a name, 192 px and 512 px icons, `start_url` and a display mode. A service worker is not required — [MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable)
- The page must come from HTTPS, or from `localhost` or `127.0.0.1`, with any port — [MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable)
- Safari on macOS can add any site to the Dock. Desktop Firefox does not install from a manifest — [MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable)
- Browser notifications work only in secure contexts in some or all browsers — [MDN](https://developer.mozilla.org/en-US/docs/Web/API/Notification)
- `axum-server` 0.9.2 (11 November 2026, MIT) serves axum programs over rustls — [README](https://github.com/programatik29/axum-server/blob/master/README.md)
- `rcgen` 0.14.12 (7 December 2026, MIT or Apache-2.0) is available for creating certificates — [crates.io](https://crates.io/crates/rcgen)
- Chrome 142 and later ask permission when a public site contacts the local network — [Chrome](https://developer.chrome.com/blog/local-network-access)

### Inferences
- Installable dashboard: small. Add a manifest route and two PNG icons (only an SVG exists now). Skip the service worker: an offline copy of a live monitor shows stale data. An installed window opened while the program is stopped will show an error page, so pair this with start at login.
- Over plain HTTP from another PC, installing and notifications will not work. Users will see this as a bug unless it is documented.
- Today the token crosses the network unencrypted, because remote use is plain HTTP. State this in the documentation now.
- Built-in TLS with a self-signed certificate: avoid. Browsers warn, phones make trusting it awkward, and the "other PCs" feature would need certificate pinning and rejects `https://` today. Users would learn to click through warnings.
- Better: keep loopback, and document a VPN tool or a reverse proxy that handles certificates. Note that the server rejects unknown host names in loopback mode, so a proxy must pass a local host name, or an "allowed host" setting is needed. That setting is small and useful.
- A second, read-only token would limit damage from a leaked one, since today's token also allows stress tests and settings changes. Small.

### Gaps
- Install behaviour was not tried in browsers.

## NPU, AMD, Intel and Apple telemetry: how feasible?

### Takeaway
NPU load on Linux is a cheap read. AMD and Intel GPUs on Windows need C interfaces, and Apple's power data rests on private interfaces that macOS 27 has already broken once.

### Cited Findings
**NPU on Linux**
- Intel: `npu_busy_time_us` (kernel 6.11), `npu_memory_utilization` (6.15) and frequencies (7.2). A 1-second reading interval is recommended — [kernel ABI](https://www.kernel.org/doc/Documentation/ABI/testing/sysfs-driver-ivpu)
- AMD: the driver reports NPU time and memory per client through the same per-file statistics as GPUs — [kernel docs](https://docs.kernel.org/accel/amdxdna/amdnpu.html)
- Linux 7.1 was reported to add column use and power estimates for AMD NPUs through a device call — [Phoronix, March 2026; read only as a search summary](https://phoronix.com/news/linux-7.1-ryzen-ai-npu-power)

**NPU on Windows**
- Task Manager shows NPU columns per process — [Microsoft](https://techcommunity.microsoft.com/blog/windows-itpro-blog/task-manager-features-for-visibility-into-ai-workloads/4545150). No documented counter name was found; one answer suggests listing the device through DXCore — [Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/1692325/how-to-programatically-get-npu-utilization-using-c)

**AMD on Windows**
- ADLX 2.0 was released 9 December 2026 under MIT. It covers performance figures and GPU tuning, with C, C++, C#, Java and Python support — [ADLX](https://github.com/GPUOpen-LibrariesAndSDKs/ADLX)
- The Rust crate `adlx` is `0.0.0-alpha.1` from May 2024, older than two years — [crates.io](https://crates.io/crates/adlx)

**Intel**
- Level Zero is MIT and active (1.37.0, 7 December 2026) — [repository](https://github.com/oneapi-src/level-zero)
- On Windows, its telemetry is only permitted to administrators — [Sysman guide](https://oneapi-src.github.io/level-zero-spec/level-zero/latest/sysman/PROG.html)
- LibreHardwareMonitor 0.9.6 added temperature, clock and voltage for Intel integrated GPUs — [release notes](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases)

**Apple Silicon**
- `macmon` 0.13.0 (25 December 2026, MIT) works as a Rust library and reads CPU, GPU and NPU power and temperatures without root, through a private macOS interface — [README](https://github.com/vladkens/macmon/blob/main/readme.md)
- macOS 27 broke the earlier method, and running as root does not help. The present workaround uses undocumented counters that must be mapped for each chip, and a zero can mean "unavailable" — [README](https://github.com/vladkens/macmon/blob/main/readme.md)

**All in one**
- `all-smi` 0.31.3 (27 December 2026, Apache-2.0) covers GPUs and NPUs on several systems and has a library interface — [README](https://github.com/lablup/all-smi/blob/main/README.md). It needs Rust 1.97 — [crates.io](https://crates.io/crates/all-smi)

### Inferences
- Intel NPU load: small, a new branch beside the present GPU code. AMD NPU load: small to medium, as the sum over processes, so incomplete without root.
- NPU stress test: avoid. It needs a vendor runtime and compiled models for each make, and wgpu does not reach NPUs.
- ADLX: medium to large, mostly for hand-written bindings. On Windows, AMD GPU load and memory can come from `sysinfo`'s system-wide GPU counters and the rest from LibreHardwareMonitor.
- Apple power: wrap `macmon` without its default features. Treat zero as unknown, and expect breakage with new macOS versions and chips.
- `all-smi` as a dependency would duplicate much of this program and raise the Rust version to 1.97. Use it as a reference only.

### Gaps
- ADLX rights and which AMD driver versions it needs were not confirmed.
- Whether NPUs appear in the Windows "GPU Engine" counters needs a test on real hardware.

## Terminal user interface: how feasible?

### Takeaway
Straightforward and robust at medium effort, most useful over SSH.

### Cited Findings
- `ratatui` 0.30.2 (19 June 2026, MIT) needs Rust 1.88 — [crates.io](https://crates.io/crates/ratatui)
- It is a widget library normally used with `crossterm` — [docs](https://docs.rs/ratatui/latest/ratatui/)

### Inferences
- `Hub::snapshot` and `Hub::history` already return all that a screen needs, so no server is required. A second mode could attach to a running copy through the API.
- Limit it to a sensor list with filter, small graphs, processes and alerts. Copying the whole dashboard would double interface maintenance.
- Restore the terminal on errors and panics. Older Windows consoles may draw graphs poorly.
- No native toolchain or special rights are needed. Offer it as a feature to keep the default small.

### Gaps
- Its effect on binary size was not measured.
