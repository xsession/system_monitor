# Remember, explain and warn before controlling

System_monitor already collects most of the right readings. What it lacks is memory, attribution and a way to reach you, so build stored history, better alerts and phone notifications first. The research supports **seven of the eight planned features as top tier, and the remaining one, throttling reasons, only in part**. GPU reasons are practical, but CPU reasons need root on many Intel PCs, and no unprivileged Windows source was found. Two small driver checks deserve a place ahead of throttling: Windows drivers about to be blocked, and outdated Linux microcode. Fix one existing alert rule before adding notifications, because as written it reports healthy NVMe drives as full. Stay out of fan control, kernel drivers and in-game overlays, where the risk is highest. The demand evidence is GitHub votes and help threads, not usage data, and nothing was tested on Windows or macOS.

## Nine features earn the top tier

The order weighs usefulness against effort and risk. "Small" means days, "medium" one to three weeks of ordinary developer work. Sizes are the researchers' estimates, or mine where marked *.

| Rank | Feature | Usefulness | Effort | Main risk |
|---|---|---|---|---|
| 1 | History that survives restarts, 1 h to 30 d | High | Medium | Disk growth, changing sensor names |
| 2 | Alerts for silent sensors, silent PCs and stopped fans | High | Small | False alarms from sleeping drives and idle fans |
| 3 | Phone and chat notifications | High | Small, plus build work for HTTPS | Leaked tokens, floods |
| 4 | Drive failure warnings from SMART | High for hard drives, weaker for NVMe | Small to medium | False reassurance |
| 5 | What was running at a past moment, with GPU and disk use | High | Small to medium | Privacy, misleading zeros |
| 6 | Unexpected-restart and crash timeline | High | Medium* | Blaming the wrong driver |
| 7 | Start at login, installable web app | Medium | Small | No administrator rights at login |
| 8 | Blocked-driver and old-microcode checks (added) | High where they apply | Small* | Missing on older systems |
| 9 | Throttling reasons, GPUs first | Medium to high | Medium | Alarming people about normal limits |

**Why this order.** The four notes files answer different questions. The demand file puts history and process attribution first. The homelab file puts notifications first because they are cheap. The health file puts SMART first and the crash timeline second, but looked only at diagnosis. The feasibility file starts with process columns because the library support is already there. I put history first because process snapshots, SMART trends and the crash timeline all depend on it, then ordered the rest by value per unit of effort.

**Where the notes contradict the plan.** The health file ranks throttling history sixth of nine, below the driver checks, and the demand file found confusion about throttling but few direct votes. The installable web app has no demand evidence in the notes; it qualifies only because it is small. The crash timeline was never assessed by the feasibility file, so its effort is the least certain in the table.

## History, alerts and notifications form the base

**History.** Readings now live in memory and vanish on exit ([hub.rs](../src/hub.rs)). Users of other tools ask for [day, week and month views](https://github.com/exelban/stats/issues/1194) and [custom time ranges](https://github.com/henrygd/beszel/issues/532). Keep one-second data in memory, one-minute data for 30 days and 15-minute data for a year. For 200 sensors that is **about 104 MB for the 30 days and 84 MB for the year**, by calculation rather than measurement. Store minimum, average and maximum, since averages hide the spikes. The notes accept either SQLite or a simple file format. I favour daily append-only files: the charts only need time ranges, and old data is removed by deleting a file. Write once a minute, cap the size, and tolerate clock changes and sleep gaps.

SMART sensor ids contain the device path, such as `/dev/sda` ([smart.rs](../src/providers/smart.rs)), which can change between restarts. Use the drive's serial number as the stored key, or two drives' histories could be swapped.

**Alerts.** Hold times and "below" rules already exist. The gap is that the alert engine only examines sensors present in the current reading ([alerts.rs](../src/alerts.rs)), so one that disappears never raises an alert, and an alert already active on it never clears. Fan alarms are a [long-running request elsewhere](https://github.com/Rem0o/FanControl.Releases/issues/807), with reports of jammed and failed fans. Three details prevent false alarms:

- Sleeping drives are skipped on purpose and drop out of the readings, so they must not count as missing.
- Alert on a fan only if it was spinning earlier and its device is now warm. Many GPU fans stop when idle, and unused headers can read zero.
- When a remote PC goes silent, send one message for the PC, not one per sensor, and another when it returns.

**Fix this first.** The built-in "Disk is almost full" rule matches every storage percentage above 95. That includes an NVMe drive's "Spare blocks left", normally 100% on a healthy drive. I found this by reading the code and did not run it. Limit the rule to used space before alerts start reaching a phone.

**Notifications.** [ntfy](https://docs.ntfy.sh/publish/), [Gotify](https://gotify.net/docs/pushmsg), [Discord](https://docs.discord.com/developers/resources/webhook), [Telegram](https://core.telegram.org/bots/api#sendmessage) and a plain webhook each need one web request. Plain HTTP covers self-hosted ntfy, Gotify and local webhooks with no new dependency. Discord, Telegram and the public ntfy.sh addresses use HTTPS, which **added about 1.7 MB to a small test program** and needs a [C toolchain](https://github.com/briansmith/ring/blob/main/BUILDING.md) to build. Make HTTPS a build option and check the Android build early.

Send from a separate thread, because the present alert hook runs in the polling loop. Keep addresses and tokens in the settings file, as `alert_command` already is, and offer only a Test button in the dashboard. Anyone who guesses an ntfy.sh topic name can read it, so generate a long random one and leave the PC's name out by default.

## Drive, process and crash data explain the cause

**Drive warnings.** The tool reads several SMART values but has no built-in rule for any of them, not even "Failure predicted". It also omits attribute 187 and the NVMe critical-warning flag. In Backblaze's older data, [76.7% of failed drives showed at least one of five warning counters, against 4.2% of working drives](https://www.backblaze.com/blog/what-smart-stats-indicate-hard-drive-failures/). **The other 23.3% gave no warning**, so write "no warning signs found", never "healthy".

Alert on the drive's own failure verdict, and on the first non-zero value or any later rise in 5, 187, 197 and 198. Google found the [critical threshold for its strongest signals was one](https://www.usenix.org/legacy/event/fast07/tech/full_papers/pinheiro/pinheiro_html/index.html). For NVMe, use the critical-warning flag, spare blocks below the drive's own limit, and rising media errors. Show "life used" as wear, because [100% may not mean failure](https://intel.com/content/www/us/en/support/articles/000056596.html). Remember what was already reported, so a restart does not repeat it. Avoid alerts on raw vendor values, which caused [false alarms on Seagate drives](https://github.com/AnalogJ/scrutiny/issues/522) in Scrutiny. Leave USB flash drives alone by default, after [one report of disconnections](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/2698).

**What was running.** btop users ask to [click a past spike and see its processes](https://github.com/aristocratos/btop/issues/509). The [sysinfo version in use](https://docs.rs/sysinfo/0.40.0/sysinfo/struct.Process.html) already offers GPU and disk figures per process. Save the busiest few every 10 to 60 seconds, and whenever an alert fires. Present the list as "running at the time", not as the cause, since temperature lags load.

On Linux the library reports 0% where it cannot read GPU time, as with NVIDIA's own driver and Intel's `xe`. Show "not available" there and use NVIDIA's own interface for its cards. Process names are private, so make recording optional and leave them out of shared reports.

**Crash timeline.** Windows event 41 separates a [blue screen, a held power button and a restart with no record](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/event-id-41-restart), which can mean power loss or a hard hang. On Linux, check whether the [previous boot's log](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html) ends without a shutdown. Leave macOS out at first, as no supported source was found.

Driver changes belong on the same axis because Microsoft attributes [70% of stop errors to third-party driver code](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/stop-code-error-troubleshooting). The current scan records a driver's own date, not when it was installed, so save driver versions at each start and log the differences. Mark the tool's own stress tests too, so a crash during one is not blamed on a driver.

## Startup and driver checks are cheap; throttling needs limits

**Start at login and web app.** One command can write a [Windows registry value](https://learn.microsoft.com/en-us/windows/win32/setupapi/run-and-runonce-registry-keys), a [Linux autostart file](https://specifications.freedesktop.org/autostart-spec/latest/) or a macOS LaunchAgent. Android needs a separate design. A copy started at login lacks administrator rights, so **SMART warnings and Linux CPU power will usually be missing**; say so in the dashboard and offer a systemd unit for always-on PCs. Block a second copy from writing the same history.

The web app needs a manifest and two icons. Browsers install it only from [HTTPS or the local PC](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable), so it will not install on a phone that opens the dashboard over plain HTTP.

**Driver checks.** Since April 2026 Windows has been phasing out trust in old cross-signed drivers. It logs [event 3076 for drivers that would be blocked and 3077 for those that were](https://support.microsoft.com/en-US/Windows/Hardware/Drivers/the-windows-driver-policy). Recent Linux kernels expose an [outdated-microcode flag](https://github.com/torvalds/linux/blob/master/Documentation/admin-guide/hw-vuln/old_microcode.rst) in one file. Both are local, read-only and a natural fit for the driver scanner.

**Throttling.** NVIDIA heat and power flags are already read. Record how long each lasts and explain it: a power limit is normal at full load, while heat points to cooling. Raw flags mislead, as in [MangoHud reports of throttling at very low load](https://github.com/flightlessmango/MangoHud/issues/748), so require a minimum duration and a matching clock drop. Add [Intel](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/i915/gt/intel_gt_sysfs_pm.c) and [AMD](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/include/kgd_pp_interface.h) GPUs on Linux next. Label any CPU reason worked out from clocks and temperature as an estimate.

**Second tier.** After these nine, the best candidates are:

- **Firmware and driver update search** through [fwupd](https://github.com/fwupd/fwupd/blob/main/src/fwupdmgr.md) and [Windows Update](https://learn.microsoft.com/en-us/windows/win32/api/wuapi/nf-wuapi-iupdatesearcher-search), on request and without installing.
- **Memory speed, refresh rate and sleep-drain checks**, which catch common setup mistakes.
- **Custom sensors from a script**, the [most-wanted open Beszel request](https://github.com/henrygd/beszel/issues/337), defined only in the settings file.
- **Home Assistant over MQTT**, for a chosen set of sensors.
- **Frame-time import** from MangoHud and PresentMon.

## Avoid features that write to hardware

| Avoid | Why |
|---|---|
| Fan control | A manual speed can stay set after a crash or sleep. Stats has [stopped maintaining it](https://github.com/exelban/stats#fan-control). Stopped-fan alerts give much of the benefit. |
| Own kernel driver, or WinRing0 | Microsoft flags WinRing0 as a [known vulnerable driver](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0). FanControl's malware-flag thread drew [more than 300 comments](https://github.com/Rem0o/FanControl.Releases/issues/3016). Keep reading LibreHardwareMonitor. |
| In-game overlay | It takes separate graphics code, and an anti-cheat system has [blocked RTSS's overlay](https://www.guru3d.com/news-story/update-watch-dogs-2-anti-cheat-system-blocks-rtss-overlay-software.html) (2016). |
| Built-in HTTPS with self-signed certificates | It teaches people to click through warnings. Document a VPN or reverse proxy, and state that the token now travels unencrypted. |
| Network use per process | Sources differ by system and usually need [elevated rights](https://learn.microsoft.com/en-us/windows/win32/api/iphlpapi/nf-iphlpapi-getpertcpconnectionestats). Demand is real, so revisit it later. |
| Scraping NVIDIA's site for versions | Its [terms prohibit automated access](https://www.nvidia.com/en-us/about-nvidia/terms-of-service/). Link to the driver page. |
| Silent updates, automatic crash-and-reboot testing | Bad releases [hurt users](https://github.com/Rem0o/FanControl.Releases/issues/3307), and repeated crashes can end in [Windows recovery](https://github.com/sp00n/CoreCycler/issues/114). |
| E-mail, NPU stress tests | E-mail needs stored passwords and adds little over ntfy. NPU tests need a separate runtime for each vendor. |

Hold back a "your cooling is getting worse" score as well. No validated threshold was found, and an [active Dell patent](https://patents.google.com/patent/US9690339B2/en) describes a similar alert.

## Conclusion

Build in dependency order, which differs slightly from the ranking: correct the disk rule, add history with stable drive keys, then the new alert types, then notifications. Process snapshots, SMART trends and the crash timeline can then share the same store. Start at login and the driver checks are independent and can be added at any point.

The larger lesson is that trust matters more than the number of features. A monitor that messages your phone has to be right, and has to separate "nothing wrong" from "could not check". Before release, test on real Windows and Mac machines: event-log access, GPU use per process, and what a non-administrator can read.
