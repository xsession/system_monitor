# Desktop feature demand: hardware monitoring and stability-testing tools

How to read this: numbers such as "+93" are GitHub thumbs-up on the first post, read through the public GitHub API on 2026-12-27; "c69" is the comment count. "(old)" marks a request opened before December 2024; many of those are still open. "[snippet]" means only a search-result excerpt was seen, because the page refused automated reading (all of hwinfo.com and TechPowerUp) or was not opened. Reactions are comparable inside one project, not between projects.

## What do users most request or miss in the existing tools?

### Takeaway
The strongest signals are about trust and staying running (blocked drivers, running as a service, surviving sleep), newer hardware, disk health, and per-process attribution. For this tool, the best-evidenced gaps are long history with zoomable time ranges, process attribution, richer alarms (delay, combinations, "fan stopped", phone push) and SMART trend alerts.

### Cited Findings

**Driver blocked or flagged as malware (Windows): the largest signal found**
- FanControl "Trojan detected" +119, c276, 2025-09 — [FanControl #3410](https://github.com/Rem0o/FanControl.Releases/issues/3410)
- FanControl flagged as HackTool:Win32/Winring0 +94, c314, 2025-03 — [FanControl #3016](https://github.com/Rem0o/FanControl.Releases/issues/3016)
- LibreHardwareMonitor driver flagged as a trojan +25, c42, 2025-09 — [LHM #1844](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1844)
- Still reported in 2026 for tools carrying the old driver — [TrafficMonitor #2331](https://github.com/zhongyang219/TrafficMonitor/issues/2331)
- Microsoft has a dedicated alert page for this detection — [Microsoft Support](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0) [snippet]
- LibreHardwareMonitor replaced WinRing0 with PawnIO (PR #1857). Downstream tools say PawnIO must be installed separately and some hardware IDs were lost, so some readings can show zero — [SidebarDiagnostics releases](https://newreleases.io/project/github/thewriteway/SidebarDiagnostics/release/v3.7.4) [snippet]

**Running without a window, and surviving sleep**
- "FanControl as a Windows Service" +43, c44 (old, 2021, completed) — [FanControl #135](https://github.com/Rem0o/FanControl.Releases/issues/135); second request +15 (old) — [#52](https://github.com/Rem0o/FanControl.Releases/issues/52)
- Open Hardware Monitor "Run As Service" +7, c11 (old, open) — [OHM #1258](https://github.com/openhardwaremonitor/openhardwaremonitor/issues/1258)
- How to enable the web server when running as a service: +4 (old, open) — [LHM #1035](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1035)
- Sensors lost after wake from sleep, 2025-08 — [FanControl #3342](https://github.com/Rem0o/FanControl.Releases/issues/3342); app hangs after sleep +8, c25 (old, open) — [#2249](https://github.com/Rem0o/FanControl.Releases/issues/2249); service stops after sleep, 2026-05, open — [#4037](https://github.com/Rem0o/FanControl.Releases/issues/4037)

**Per-process attribution**
- Network use per process: btop +70 (old, open) — [btop #495](https://github.com/aristocratos/btop/issues/495); Resources +12 (old, open) — [Resources #26](https://github.com/nokyan/resources/issues/26); Mission Center +10, c29, now closed (old) — [MC #3](https://gitlab.com/mission-center-devs/mission-center/-/issues/3)
- Click a past spike to see which processes were running then: +4 (old, open) — [btop #509](https://github.com/aristocratos/btop/issues/509)
- Group processes by name +21, open, 2024-11 — [btop #979](https://github.com/aristocratos/btop/issues/979); process tree +12 (old, open) — [Resources #47](https://github.com/nokyan/resources/issues/47)

**Long history**
- Stats: expanded view over the past 24 hours, week or month, as in iStat Menus; +13 (old, completed) — [Stats #1194](https://github.com/exelban/stats/issues/1194)
- FanControl temperature history graphs +5, open, 2025-05 — [#3206](https://github.com/Rem0o/FanControl.Releases/issues/3206); earlier +5 — [#511](https://github.com/Rem0o/FanControl.Releases/issues/511) and +4 — [#185](https://github.com/Rem0o/FanControl.Releases/issues/185) (both old)
- btop CPU temperature graph +11 (old, open) — [btop #350](https://github.com/aristocratos/btop/issues/350)
- Beszel: choose a custom time slot for graphs +21, open, 2025-02 — [Beszel #532](https://github.com/henrygd/beszel/issues/532)
- HWiNFO forum poll asks for persistent graph history with windows from 30 seconds to 30 days; graphs start only when opened and data is lost when closed (old) — [HWiNFO forum](https://www.hwinfo.com/forum/threads/option-to-enable-graph-data-history.6650) [snippet]
- LHM: plotting a 24-hour range uses too much CPU (old, open) — [LHM #1262](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1262); show absolute clock times on the axis, 2025-01, open — [LHM #1588](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1588)

**Better alarms**
- FanControl "Alarms" +13, c23, opened 2022, comments through 2026-02, still open. Asks for: pump or fan stopped, value too low, a delay to ignore glitches, AND/OR combinations, sound, shutdown. Commenters report a cable stuck in a fan, a failed GPU fan and a disconnected splitter; some run HWiNFO alongside just for alerts — [FanControl #807](https://github.com/Rem0o/FanControl.Releases/issues/807)
- Beszel webhook/push notifications +16 (old, completed) — [Beszel #71](https://github.com/henrygd/beszel/issues/71)
- Stats: notify by average or hottest core +5 (old, completed) — [Stats #1124](https://github.com/exelban/stats/issues/1124)

**Drive health**
- Beszel SMART support +31, c57, 2025-01, completed — [Beszel #373](https://github.com/henrygd/beszel/issues/373)
- Alert when SMART fails +11, 2025-10, completed — [#1326](https://github.com/henrygd/beszel/issues/1326); thresholds on specific SMART values +9, open, 2026-01 — [#1596](https://github.com/henrygd/beszel/issues/1596); written data and endurance +6, open, 2026-07 — [#2166](https://github.com/henrygd/beszel/issues/2166)
- Caution: USB flash drives disconnected when SMART was queried through SCSI pass-through, 2026-12, open — [LHM #2698](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/2698)

**Frame rate and frame times**
- LHM: NVIDIA FPS sensor +7 (old, open) — [LHM #689](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/689); PresentMon FPS +5 (old, open) — [LHM #1312](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1312)
- MangoHud: show generated frames separately +19, open, 2025-06 — [MangoHud #1732](https://github.com/flightlessmango/MangoHud/issues/1732)
- CapFrameX is built on PresentMon and uses RTSS for its overlay — [CapFrameX](https://github.com/CXWorld/CapFrameX) [snippet]

**Newer sensors and lists**
- Intel Arc support in LHM: +14 (old, duplicate) — [LHM #1027](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1027)
- NVIDIA memory temperature +9 (old, open) — [LHM #407](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/407)
- CPU fan speed +38, open, 2024-12 — [btop #1001](https://github.com/aristocratos/btop/issues/1001); NPU use, c43, open (old) — [MC #239](https://gitlab.com/mission-center-devs/mission-center/-/issues/239)
- User-defined values (own script or number) +29, open, 2024-12 — [Beszel #337](https://github.com/henrygd/beszel/issues/337)
- Highest-loaded core shown +8 (old, open) — [MangoHud #800](https://github.com/flightlessmango/MangoHud/issues/800)
- GPU connector current per pin: RTX Lens reads ASUS Astral, WireView Pro II and MSI PSU sensors and can alert a phone or shut down the PC — [Tom's Hardware](https://www.tomshardware.com/pc-components/gpus/the-rtx-5090s-16-pin-connector-just-got-a-free-pin-by-pin-watchdog-rtx-lens-taps-asus-astral-wireview-pro-ii-and-msi-psu-sensors-to-alert-your-phone-or-shut-down-your-pc) (headline only; body not readable). An open-source guard uses 9.5 A for 15 seconds as its default limit; most cards expose no per-pin data — [Guru3D](https://www.guru3d.com/story/opensource-12vhpwr-guard-can-shut-down-asus-rtx-5090-systems-before-sustained-connector-overcurrent/) [snippet]. A Linux driver exists for ROG Astral — [Phoronix](https://phoronix.com/news/ASUS-ROG-Astral-12VHPWR) [snippet]

**Logging control**
- HWiNFO users asked for selected sensors only, separate log interval, and a stop timer (old) — [selection](https://www.hwinfo.com/forum/threads/feature-request-independent-settings-for-logging-log-interval-and-which-sensors-get-logged.6227/), [timer](https://www.hwinfo.com/forum/threads/possible-to-add-a-timer-for-logging.7939/) [snippets]
- Log only checked sensors (old, open) — [LHM #1398](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1398); delete logs after a set time +4 (old, open) — [OHM #1230](https://github.com/openhardwaremonitor/openhardwaremonitor/issues/1230)

**Stability testing**
- CoreCycler has few votes per issue; the top two at +2: raise the Curve Optimizer offset automatically on failure (open, 2024-12) — [#99](https://github.com/sp00n/CoreCycler/issues/99), and the blocked driver — [#149](https://github.com/sp00n/CoreCycler/issues/149)
- Continue with the remaining cores after an automatic resume, open, 2025-03 — [#106](https://github.com/sp00n/CoreCycler/issues/106)
- Chain several test configurations, completed 2025, c16 — [#135](https://github.com/sp00n/CoreCycler/issues/135)
- OCCT 17 (30 June 2026): memory test rebuilt from 16 combinable blocks with 6 presets, enhanced crash recovery, monitoring data written straight to disk — [OCBASE](https://www.ocbase.com/news/occt-v17-stable-release)
- OCCT sells test reports to its supporters and has a monitoring-only step usable between tests in a schedule — [OCBASE](https://www.ocbase.com/personal-features)

**Features where this tool is already level or ahead**
- HWiNFO 8.61 Beta (18 November 2026) added a REST API server, limited to 12 hours in the free edition — [Igor's Lab](https://www.igorslab.de/en/hwinfo-8-61-rest-api-web-server-cpu-gpu-sensor-data-smartphones-tablets-secondary-pcs/) [snippet]; 8.70 adds a customisable web dashboard — [Neowin](https://neowin.net/news/hwinfo-now-lets-you-monitor-your-pcs-temperatures-from-your-phone) [snippet]
- LHM's Prometheus request was only completed in 2025 — [LHM #1648](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1648)
- Linux version of FanControl +93, c69, still open (old) — [FanControl #535](https://github.com/Rem0o/FanControl.Releases/issues/535)

### Inferences
- Votes for a request that is "completed" show past demand; they do not show an unmet need. Open requests with recent comments (#807, Beszel #532, #1596, #337) are the better guide.
- A clear "why is this sensor missing" page (driver absent, blocked, no permission, unsupported chip) answers the largest complaint cluster without shipping a kernel driver.
- Alarm quality is a cheap, strong improvement: duration, hysteresis, below/zero/stale conditions, AND/OR, webhook or ntfy push. Check which of these the tool already has.
- An embedded history store with downsampling is a prerequisite for process attribution, comparison and trend alerts.

### Gaps
- No direct Reddit or Overclock.net vote counts were obtained.
- HWiNFO, GPU-Z, HWMonitor, MSI Afterburner and y-cruncher have no public vote-ranked tracker that was readable; nothing solid was found for y-cruncher, HWMonitor or GPU-Z requests.
- Scrutiny's issue ranking could not be read (API limit).

## Which features help an ordinary user diagnose a problem?

### Takeaway
People can see numbers but must do the diagnosis by hand. The useful additions connect a symptom to a cause: a throttling explanation with duration, a process list at any past moment, a report after an unexpected shutdown, a sleep-drain report, and log import with side-by-side comparison.

### Cited Findings

**Throttling explained**
- A December 2026 guide needs eight manual stages, including a Python script, to find throttling in an HWiNFO log. It judges flags by how long they last, whether clocks fell at the same time, and which came first — [Tech Insider](https://tech-insider.org/hwinfo-sensor-logging-find-throttling-13-steps-45-min/)
- HWiNFO users repeatedly ask what limit flags mean; one reply says a power limit is normal — [HWiNFO forum](https://www.hwinfo.com/forum/threads/performance-limit-and-thermal-throttling.3335) (old) [snippet]
- Raw flags mislead: "always displays Throttling Power" at very low load, c26 (old) — [MangoHud #748](https://github.com/flightlessmango/MangoHud/issues/748); constant throttling report at idle, c9 (old) — [LACT #307](https://github.com/ilya-zlobintsev/LACT/issues/307)

**What was running when it got hot**
- btop #509 (above) states the need directly: knowing a spike happened is not enough to find its cause — [btop #509](https://github.com/aristocratos/btop/issues/509)
- A Mac user with TG Pro had a log of when it got hot but could not tell which process caused it — [Apple forum](https://discussions-kr-prz.apple.com/thread/256176550) [snippet; page failed to load]
- On Linux the usual answer is atop or sar, which must already be recording — [Linux Today](https://www.linuxtoday.com/blog/finding-which-process-caused-a-cpu-spike-on-a-linux-server/) [snippet]

**Log viewing and comparison**
- HWiNFO's add-ons page lists the third-party Generic Log Viewer to analyse and compare logs — [HWiNFO add-ons](https://www.hwinfo.com/add-ons/) [snippet]
- Its long-running forum thread shows CSV separator and decimal-comma trouble — [HWiNFO forum](https://hwinfo.com/forum/threads/logviewer-for-hwinfo-is-available.802/page-7) [snippet]
- PC maker XMG asks customers for an HWiNFO CSV log as evidence for support — [XMG](https://help.xmg.gg/hc/en-gb/articles/17824800029725) [snippet: title only]
- HD2 Log Viewer runs 44 rule-based checks on an HWiNFO CSV and shows Critical/Warning/Info cards with plain wording, evidence values and a chart link, softens the wording when evidence is weak, and copies a paste-ready summary. Latest release 2026-10-30; only 6 stars, so it is a design example, not proof of demand — [GitHub](https://github.com/errorx2/hd2-log-viewer)

**After a sudden shutdown**
- Many Microsoft Q&A threads concern Kernel-Power 41. Answers say the event only shows a dirty shutdown, and that a non-zero BugcheckCode points to a blue screen — [example thread](https://learn.microsoft.com/en-us/answers/questions/5678306/random-shutdown-kernel-power-event-id-41-hardware) [snippet]
- Truncated last rows are a known problem in crash logs; HD2 Log Viewer cleans them up — [GitHub](https://github.com/errorx2/hd2-log-viewer)

**Sleep and idle drain**
- Windows records this already. `powercfg /sleepstudy` gives drain per session, the five most active components and the wake reason, for up to 28 days. Microsoft marks 1 percent per hour or more red and 0.33 to 1 percent yellow. It needs an administrator and a Modern Standby PC — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-sleepstudy) (page updated January 2025)
- The report sometimes shows high drain without naming a culprit — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-sleepstudy-common-problem-examples) [snippet]
- Users still report overnight drain — [Microsoft Tech Community](https://techcommunity.microsoft.com/discussions/windows11/massive-battery-drain-overnight-with-windows-shut-down/4466899) (November 2025) [snippet]

**The monitor as the cause**
- HWiNFO's known-issues page says reading some sensors (embedded controller, Dell SMI, drive SMART) can raise load or latency, and advises disabling those items — [HWiNFO forum](https://www.hwinfo.com/forum/threads/known-issues.412) [snippet]
- A "Profiling Time" column is used to find slow sensors — [HWiNFO forum](https://www.hwinfo.com/forum/threads/polling-too-slow.6839/#post-27526) [snippet]
- Avoid waking the NVIDIA laptop GPU: +14 (old, completed) — [btop #738](https://github.com/aristocratos/btop/issues/738)
- "Resources uses too much resources", 2025-03 — [Resources #478](https://github.com/nokyan/resources/issues/478); high CPU use, c25, open, 2025-05 — [MC #384](https://gitlab.com/mission-center-devs/mission-center/-/issues/384)

### Inferences
Suggested order, judged by evidence, fit and effort (all my judgement):

| Feature | Evidence | Effort |
|---|---|---|
| Stored history with 1 h / 24 h / 7 d / 30 d ranges | strong, several tools | medium |
| Top processes saved with each spike or alert, shown by clicking the graph | medium votes, clearly stated need | medium |
| Alarm delay, combinations, "stopped", "missing", webhook push | strong, recent | low |
| Throttling episodes: reason, duration, clock loss, plain explanation | strong confusion signal, few direct votes | medium |
| SMART trend and endurance alerts | strong in Beszel | low to medium |
| "What happened before the last shutdown" report | many help threads, no votes | medium |
| Import HWiNFO/other CSV and overlay two logs | tools exist for it | medium |
| Sleep-drain report (Windows sleepstudy; Linux battery before/after suspend) | documented need, no votes | low to medium |
| Per-sensor read time and "do not wake this device" | medium | low |
| Test resume after a crash, continuing with remaining cores | small, but OCCT invests in it | medium |

- Throttle messages should require a minimum duration and a matching clock drop, and call a power limit normal unless performance suffers.
- Process names are private data; reports meant for sharing should let the user remove them.

### Gaps
- No survey ranks these diagnostic features. The case for shutdown, sleep and throttling reports rests on help threads and workarounds, not on votes.
- The Linux sleep-drain method was not researched.

## Which often-requested features are risky, unmaintainable or little used?

### Takeaway
Fan control is wanted but creates a permanent support burden and can fail unsafely after sleep. Hardware writes, a bundled kernel driver and an in-game overlay should stay out; reading and explaining is the safer scope.

### Cited Findings
- **Fan control, macOS:** Stats lists it as "not maintained" and in "legacy mode", with no time for support — [Stats README](https://github.com/exelban/stats#fan-control). People still ask: +9, 2026-06 — [#3344](https://github.com/exelban/stats/issues/3344). There are 91 issues matching "fan control" in the title search — [search](https://github.com/exelban/stats/issues?q=is%3Aissue+%22fan+control%22+in%3Atitle)
- **Fan control failure after sleep:** fans at 100% +7, c14, 2026 — [Stats #2977](https://github.com/exelban/stats/issues/2977); configuration changes on wake, 2026-02 — [FanControl #3919](https://github.com/Rem0o/FanControl.Releases/issues/3919); fancontrol not working after wake +10 (old, open) — [lm-sensors #172](https://github.com/lm-sensors/lm-sensors/issues/172)
- **Fan control per board:** one MSI board thread reached 160 comments — [LHM #1513](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1513)
- **Conflicts:** an open 2026-08 report blames black screens on FanControl together with AMD's ADLX — [FanControl #4118](https://github.com/Rem0o/FanControl.Releases/issues/4118) (user claim, unconfirmed)
- **Kernel driver:** see the malware flags above. A forum claim that some anti-cheat systems ban PawnIO is anecdotal and unverified — [Hardware Canucks](https://hardwarecanucks.com/forum/threads/replacement-for-winring0.90203/) [snippet]. Riot Vanguard blocked an older FanControl driver, +11 (old) — [FanControl #1694](https://github.com/Rem0o/FanControl.Releases/issues/1694)
- **Automatic crash-and-reboot testing:** repeated crashes can send Windows to its recovery screen, c5, 2025-03 — [CoreCycler #114](https://github.com/sp00n/CoreCycler/issues/114); a crash can corrupt the resume file — [#113](https://github.com/sp00n/CoreCycler/issues/113)
- **Overlay:** MangoHud issues include games not launching, c89 (old) — [#1014](https://github.com/flightlessmango/MangoHud/issues/1014) — and the Steam overlay becoming invisible, 2026-05, c25 — [#2049](https://github.com/flightlessmango/MangoHud/issues/2049)
- **Automatic updates:** requested, +7, open — [FanControl #2742](https://github.com/Rem0o/FanControl.Releases/issues/2742) — but bad releases hurt: "DO NOT UPDATE TO V229" +16, c54 — [#3307](https://github.com/Rem0o/FanControl.Releases/issues/3307)
- **Per-application profiles:** closed as not planned in FanControl, +10 (old) — [#97](https://github.com/Rem0o/FanControl.Releases/issues/97); LACT built it, then had detection bugs — [LACT #474](https://github.com/ilya-zlobintsev/LACT/issues/474)

### Inferences
- Detecting that a fan or pump stopped gives much of the safety value of fan control with no hardware writes.
- Shutdown on a critical value is useful but should be off by default, need a sustained reading, and show a cancellable countdown.
- Frame-time data is better imported (PresentMon, CapFrameX or MangoHud CSV files) than captured by an injected overlay.
- Notify about new versions; do not install them silently.
- The safest form of crash resume is a flushed progress file and a prompt at the next start, not automatic login and reboot loops.

### Gaps
- No usage figures were found for any tool, so "little used" cannot be shown for any feature.
- No anti-cheat vendor statement about PawnIO was found.
- Overclocking and undervolting were not researched beyond CoreCycler and LACT; excluding them is a judgement based on the same write-access risk.
