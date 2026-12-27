# Hardware failure prediction and driver, firmware, crash, heat and battery diagnosis

Researched 2026-12-27. "[OLD]" marks evidence more than about two years old. "Cited Findings" are what sources state; "Inferences" are the researcher's own. Facts read from code or header files are cited to that file. A light text search of the project's `src` shows it already contains some handling of NVIDIA throttle reasons, NVIDIA Xid, PCIe link speed/width, `ConfiguredClockSpeed`, Secure Boot state, battery cycle count and NVMe `percentage_used`; it shows no hits for fwupd, pstore, coredumpctl, Kernel-Power, LiveKernelEvent, reliability records, refresh rate, sleepstudy or the Windows Update search API. The search was by keyword only, so depth of the existing handling was not reviewed.

## Which SMART/NVMe attributes predict failure, and how do tools use real failure rates?

### Takeaway
For hard drives, five raw counters (5, 187, 188, 197, 198) carry most of the usable signal, and the first non-zero event matters. But a quarter to a half of failed drives give no warning, so "no warning" must never be shown as "healthy". For NVMe the evidence is much weaker, and slow-drive failures are not visible in SMART at all.

### Cited Findings
- Backblaze: 76.7% of failed drives had at least one of SMART 5, 187, 188, 197, 198 above zero, against 4.2% of working drives; 23.3% of failed drives showed no warning. 197 and 198 are strongly correlated. Most counters are cumulative, so the period over which errors occur matters. [OLD, about 2016] — [Backblaze](https://www.backblaze.com/blog/what-smart-stats-indicate-hard-drive-failures/)
- Google, over 100,000 consumer ATA drives: after the first scan error a drive is 39 times more likely to fail within 60 days; first reallocation 14 times; first offline reallocation 21 times; first probational count 16 times. The critical threshold for scan errors, reallocations and probational counts is one. [OLD, 2007] — [Pinheiro et al., FAST '07](https://www.usenix.org/legacy/event/fast07/tech/full_papers/pinheiro/pinheiro_html/index.html)
- Same study: over 56% of failed drives had no count in any of the four strong signals; with all other SMART parameters except temperature added, 36% still showed nothing. — [Pinheiro et al.](https://www.usenix.org/legacy/event/fast07/tech/full_papers/pinheiro/pinheiro_html/index.html)
- Scrutiny (MIT licence) ships value buckets with an annual failure rate and error interval for each. It marks a *critical* attribute failed at a bucket rate of 10% or more; a non-critical one gets a warning at 10% and failed at 20%. It skips these buckets on solid-state drives because "Backblaze observed failure rates are derived from spinning HDDs". — [smart_ata_attribute.go](https://github.com/AnalogJ/scrutiny/blob/master/webapp/backend/pkg/models/measurements/smart_ata_attribute.go), [licence](https://github.com/AnalogJ/scrutiny/blob/master/LICENSE)
- Scrutiny bucket values (annual failure rate) — [ata_attribute_metadata.go](https://github.com/AnalogJ/scrutiny/blob/master/webapp/backend/pkg/thresholds/ata_attribute_metadata.go):

| Attribute | Zero | Low non-zero | Higher |
|---|---|---|---|
| 5 reallocated | 2.5% | 1-4: 2.7%; 4-16: 7.5% | 16-70: 24%; 70-260: 36%; 260-1100: 57% |
| 187 reported uncorrectable | 2.8% | 1: 34% | 3-6: 50%; 11-20: 53% |
| 197 pending | 2.6% | 1-2: 34% | 2-6: 68%; 16-40: 96% |
| 198 offline uncorrectable | 2.9% | 1-2: 81% | 2-4: 112% (annualised, so can exceed 100%) |
| 188 command timeout | 2.5% (0-100) | 100 to 13 billion: 10% | 13 to 26 billion: 33% |

- Scrutiny set the 188 lower bucket "arbitrarily", to avoid alerts from low counts such as those caused by a bad cable, and unpacks Seagate's three-part raw value. — [ata_attribute_metadata.go](https://github.com/AnalogJ/scrutiny/blob/master/webapp/backend/pkg/thresholds/ata_attribute_metadata.go)
- For NVMe, Scrutiny has no observed failure rates. It treats critical_warning, available_spare, percentage_used, media_errors and num_err_log_entries as critical. — [nvme_attribute_metadata.go](https://github.com/AnalogJ/scrutiny/blob/master/webapp/backend/pkg/thresholds/nvme_attribute_metadata.go)
- Alibaba, over one million data-centre NVMe drives: fail-slow failures show negligible correlation with SMART, and only 0.22% of fail-slow drives go on to fail-stop. The paper calls SMART "an essential set of indicators for fail-stop failures". High write amplification is no longer a concern. [OLD, 2022] — [Lu et al., ATC '22](https://www.usenix.org/system/files/atc22-lu.pdf)
- NVMe Percentage Used of 100 means the estimated endurance is consumed, but may not indicate a device failure. Media Errors counts unrecovered data integrity errors. — [Intel](https://intel.com/content/www/us/en/support/articles/000056596.html) (read from a search extract)
- Backblaze: temperature is the only SMART value almost all its SSDs report; wear attributes differ by maker and some omit them. Average SSD temperature was 34.9 C. The report does not tie any attribute to failure. [OLD, 2022 data] — [Backblaze SSD Edition](https://www.backblaze.com/blog/ssd-edition-2022-drive-stats-review/)
- Current base rate: Backblaze's quarterly hard-drive failure rate was 1.73% annualised in Q2 2026. — [press release](https://www.morningstar.com/news/business-wire/20260929525932/backblaze-publishes-q2-2026-drive-stats-quarterly-failure-rate-rises-to-173) (headline and search extract only; page refused direct reading)
- Drive firmware can be the fault. Samsung attributed abnormally fast health loss on the 990 Pro to firmware and released a fix in February 2023. [OLD] — [Tom's Hardware](https://www.tomshardware.com/news/samsung-990-pro-firmware-update-released-ssd-health)
- smartmontools' drive database includes per-model, per-firmware warnings such as "A firmware update for this drive may be available". Examples seen are mostly older SATA drives. — [drivedb.h](https://github.com/smartmontools/smartmontools/blob/master/smartmontools/drivedb.h)
- Windows has a built-in fallback, `Get-StorageReliabilityCounter`, with temperature, wear, power-on hours and corrected/uncorrected errors. In Microsoft's own sample output the Wear field is blank. — [Microsoft Learn](https://learn.microsoft.com/en-us/powershell/module/storage/get-storagereliabilitycounter)

### Inferences
- **Check: SMART trend, not snapshot.** Store every reading and alert on the first non-zero or any rise in 5, 187, 197, 198. Show "drives with this value failed at about X% per year in Backblaze's fleet", with the source and the caveat that it is a data-centre fleet. All OSes via smartctl; administrator/root needed. Usefulness: high for hard drives.
- **Check: NVMe rules.** Alert when critical_warning is non-zero, available_spare is at or below its reported threshold, or media_errors rises. Show percentage_used as wear with a projected date, not as failure risk. Do not alert on num_err_log_entries alone: harmless unsupported commands are often counted (researcher knowledge, unsourced).
- **Check: slow drive.** Because SMART misses fail-slow, record latency per request during normal use or the existing stability test and compare with the drive's own history. Usefulness for home PCs is unproven.
- **Check: cable.** A rising interface CRC count (199) with clean 5/197/198 suggests cable or port rather than disk (common practice; no source fetched).
- **Check: wear rate anomaly.** Percentage_used rising much faster than bytes written would have caught the 990 Pro case.
- Always display wording such as "no warning signs found; about a quarter or more of failed drives give none".
- Scrutiny's MIT table can be reused with its copyright notice. Its bucket data is old and the intervals are wide.

### Gaps
- No failure-rate buckets for consumer NVMe drives were found.
- The date and drive mix behind Scrutiny's buckets were not established; some are non-monotonic, which suggests small samples.
- Whether media_errors predicts whole-drive NVMe failure was not quantified from the Alibaba paper.

## How can a program check for newer firmware, BIOS and drivers without its own database?

### Takeaway
Ask the operating system: fwupd on Linux and the Windows Update Agent search on Windows are read-only, supported and match hardware for you. NVIDIA version data is reachable, but its site terms restrict automated access. No supported AMD or Intel feed was found. Three local checks need no network: the Linux `old_microcode` flag, Windows driver-policy events, and Secure Boot certificate status.

### Cited Findings
**Linux**
- `fwupdmgr get-updates` lists available firmware updates; `refresh` downloads metadata; `security` lists host security attributes; `get-bios-settings` reads BIOS settings. `--json` exists, but the text output is not guaranteed stable between versions. — [fwupdmgr manual](https://github.com/fwupd/fwupd/blob/main/src/fwupdmgr.md)
- fwupd has a D-Bus interface usable from any language; most desktops already refresh the metadata at session start. Signed firmware for non-removable devices needs administrator rights to install. — [LVFS docs](https://lvfs.readthedocs.io/en/latest/intro.html)
- Coverage depends on vendors choosing to upload firmware. — [LVFS docs](https://lvfs.readthedocs.io/en/latest/intro.html)
- LVFS logs IP address, country, time, file name and user agent for firmware downloads; address, country and user agent are cleared after 3 years. Uploading reports or host-security results sends a hashed machine ID and is a separate action. — [LVFS privacy policy](https://lvfs.readthedocs.io/en/latest/privacy.html)
- fwupd rates host security HSI:0 (insecure) upward, with per-attribute explanations. — [HSI spec](https://fwupd.github.io/libfwupdplugin/hsi.html)
- The kernel "keeps a table of released microcode" and reports "Vulnerable" in `/sys/devices/system/cpu/vulnerabilities/old_microcode` when the CPU's microcode was older at boot; the issue may be security or functional. — [kernel docs](https://github.com/torvalds/linux/blob/master/Documentation/admin-guide/hw-vuln/old_microcode.rst), [sysfs ABI](https://github.com/torvalds/linux/blob/master/Documentation/ABI/testing/sysfs-devices-system-cpu)

**Windows**
- `IUpdateSearcher::Search` accepts `Type='Driver'`; `BrowseOnly=1` finds optional updates. Criteria can be combined, for example with `IsInstalled=0`. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/api/wuapi/nf-wuapi-iupdatesearcher-search)
- `IWindowsDriverUpdate` gives the driver class plus the matching device's problem number and status. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/api/wuapi/nn-wuapi-iwindowsdriverupdate)
- Searching, downloading and installing are separate steps, and the sample supports no-download and no-install modes. Microsoft warns of higher than normal memory use while scanning. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/wua_sdk/searching--downloading--and-installing-updates)
- Microsoft is expiring old drivers from Windows Update; the first batch was completed by 23 February 2026. — [Microsoft Tech Community](https://techcommunity.microsoft.com/blog/hardwaredevcenter/removal-of-unwanted-drivers-from-windows-update/4425647) (search extract)
- New in 2026: from the April 2026 update, Windows 11 24H2/25H2/26H1 stops trusting old cross-signed kernel drivers by default. — [Microsoft Tech Community](https://techcommunity.microsoft.com/blog/windows-itpro-blog/advancing-windows-driver-security-removing-trust-for-the-cross-signed-driver-pro/4504818) (search extract)
- That policy starts in evaluation mode and moves to enforcement after at least 30 days, 250 hours of use and 3 restarts with no violation. The log `Microsoft-Windows-CodeIntegrity/Operational` records ID 3076 (would be blocked) and 3077 (blocked). Match policy GUID `784C4414-79F4-4C32-A6A5-F0FB42A51D0D` (audit) or `8F9CB695-5D48-48D6-A329-7202B44607E3` (enforce). — [Microsoft Support](https://support.microsoft.com/en-US/Windows/Hardware/Drivers/the-windows-driver-policy)
- 2011 Secure Boot certificates began expiring in June 2026. PCs without the 2023 ones still start and take normal updates, but get no new early-boot protection. — [Microsoft Support](https://support.microsoft.com/help/5062710)
- Check registry value `UEFICA2023Status` (`Updated` = success), any `UEFICA2023Error`, and System events 1808 success, 1801 incomplete, 1800 restart needed, 1803 missing key, 1795 firmware error. — [Microsoft Learn, Server article](https://learn.microsoft.com/en-us/troubleshoot/windows-server/windows-security/troubleshoot-windows-server-secure-boot-certificate-update-issues)

**GPU vendors**
- NVIDIA serves a plain-text latest Linux driver version; it returned 620.73.04 on 2026-12-27. — [latest.txt](https://download.nvidia.com/XFree86/Linux-x86_64/latest.txt)
- An undocumented NVIDIA lookup endpoint returned Windows version 621.47, dated 1 December 2026, for a sample GPU ID. — [endpoint tested](https://gfwsl.geforce.com/services_toolkit/services/com/nvidia/services/AjaxDriverService.php?func=DriverManualLookup&pfid=929&osID=57&languageCode=1033&isWHQL=1&dch=1&sort1=0&numberOfResults=1)
- NVIDIA's site terms prohibit using a robot, scraper "or any other automatic device" to access or monitor the site, and limit downloads to personal, non-commercial use unless licensed otherwise. — [NVIDIA terms](https://www.nvidia.com/en-us/about-nvidia/terms-of-service/)
- TinyNvidiaUpdateChecker (GPLv3) already does this check for NVIDIA. — [GitHub](https://github.com/ElPumpo/TinyNvidiaUpdateChecker). PC Gamer notes such a tool breaks if NVIDIA changes the interface [OLD] — [PC Gamer](https://www.pcgamer.com/this-tiny-tool-checks-for-nvidia-updates-if-you-dont-want-to-use-geforce-experience)
- AMD offers its own Windows Auto-Detect tool. — [AMD](https://www.amd.com/en/support/download/drivers.html)

**Known-bad versions**
- Intel's 13th/14th-generation desktop instability is treated by microcode 0x12B, supplemented by 0x12F (May 2025). — [Intel Community](https://community.intel.com/t5/Processors/Intel-Core-13th-and-14th-Gen-Vmin-Shift-Instabilty-Update-New/m-p/1686948). Intel said 0x12B must be loaded through a BIOS update. — [Intel Community](https://community.intel.com/t5/Blogs/Tech-Innovation/Client/Intel-Core-13th-and-14th-Gen-Desktop-Instability-Root-Cause/post/1640815/highlight/true) (search extract)

### Inferences
- **Check: firmware updates (Linux).** Call fwupd over D-Bus or parse `--json`; no root expected for reading. Show "not covered by LVFS" separately from "up to date". Never call the report-upload commands. Usefulness: high on supported laptops, low on many self-built PCs.
- **Check: driver updates (Windows).** Search only, on user request, in the background: `IsInstalled=0 and Type='Driver'`. Windows Update may lag the vendor, so say "Windows Update offers", not "latest". Usefulness: high for devices with a problem code, moderate otherwise.
- **Check: driver will be blocked.** Read 3076/3077 events. Timely, specific, local, and not seen in the other tools reviewed. Usefulness: high.
- **Check: Secure Boot certificates.** Registry plus events. Timely; suggest a BIOS update on 1795/1803. The registry detail comes from a Server article, so test on Windows 11.
- **Check: old microcode (Linux).** One readable file, no network. Usefulness: high for its cost; needs a recent kernel, so hide it if the file is absent.
- **Check: Intel Raptor Lake microcode.** CPU model plus microcode revision; warn below 0x12B, mention 0x12F. The affected-model list must be taken from Intel before shipping.
- **NVIDIA:** the safest option is to link to the driver page and show the installed version, or read the distribution's package candidate on Linux. If the endpoint is used, make it opt-in, low-frequency and failure-tolerant. Whether the terms cover this endpoint is a legal question not resolved here.
- **BIOS:** no general cross-vendor feed was found. Show version, date and age, and link to the board vendor. Do not call a BIOS "outdated" from age alone.
- **Linux drivers:** compare installed and candidate package versions through the package manager; Ubuntu users can run `ubuntu-drivers` (not researched in detail).
- **macOS:** firmware and Apple drivers arrive with system updates, so the useful check is a pending system update (`softwareupdate --list`; not verified in this research).

### Gaps
- AMD and Intel terms on automated version checks: AMD's page showed only a personal/informational-use clause; Intel's refused access.
- No source was found on how far Windows Update lags vendor drivers.
- Privileges for the Windows Update search were not stated in the pages read; test as a standard user.

## Which boot, crash and reliability data can be read?

### Takeaway
All three desktop systems keep enough to build a "what crashed and when" timeline. The best single step is to classify each unexpected restart as blue screen, power button held, or no record at all (often power or hardware). Repeat hardware crashes deserve strong wording, since one crash makes another far more likely.

### Cited Findings
**Why it matters**
- Study of one million consumer PCs: with at least 30 days of CPU time, the chance of a CPU-subsystem crash was 1 in 190; after one such crash, a second was 1 in 3.3. Among machines that recurred, 84% did so within 10 days of CPU time and 97% within a month. Overclocking raised one-bit memory failures by a factor of 4. Machines running just below rated speed were 39% to 80% less likely to crash. [OLD, 2011] — [Nightingale et al.](https://www.microsoft.com/en-us/research/wp-content/uploads/2016/02/eurosys84-nightingale.pdf)
- Microsoft's analysis of stop errors: 70% third-party driver code, 10% hardware, 5% Microsoft code, 15% unknown. — [Microsoft Learn](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/stop-code-error-troubleshooting)

**Windows**
- Event 41 rules: non-zero `BugcheckCode` (decimal) = blue screen; non-zero `PowerButtonTimestamp` = button held; all zero = possibly power supply, power loss or hard hang. An event 46 from volmgr means the crash dump could not be set up. Suggested checks for the all-zero case: overclocking, memory, power supply, overheating. Related: 6008 dirty shutdown, 6006 clean, 1074 planned. — [Microsoft Learn, updated Feb 2026](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/event-id-41-restart)
- Small dumps are kept in `%SystemRoot%\Minidump`, with loaded and unloaded module lists, but may not reveal errors outside the running thread. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/small-memory-dump)
- Bug check 0x124 typically means physical hardware failure: heat, memory, processor or overclocking. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/bug-check-0x124---whea-uncorrectable-error)
- LiveKernelEvent codes are poorly documented: a Microsoft Q&A answer says there is no official explanation. — [Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/163357/what-are-livekernelevents-in-windows). A third-party guide links code 141 to the GPU not responding in time. — [Windows Report](https://windowsreport.com/fix-live-kernel-event-141-error/)
- Reliability Monitor data is readable in `Root\CIMV2`: `Win32_ReliabilityRecords` and `Win32_ReliabilityStabilityMetrics` (index 1 to 10). The policy is on by default on client Windows. Documentation is archived ("previous versions"). — [Metrics](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/racwmiprov/win32-reliabilitystabilitymetrics), [Records](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/racwmiprov/win32-reliabilityrecords)

**Linux**
- `journalctl --list-boots` lists boots with first and last times. Users in groups `systemd-journal`, `adm` or `wheel` can read all journals. — [journalctl](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html)
- pstore keeps the end of the console log from a panic across restarts. — [kernel ABI](https://github.com/torvalds/linux/blob/master/Documentation/ABI/testing/pstore). systemd-pstore writes it to the journal at boot and optionally to `/var/lib/systemd/pstore/`. — [systemd-pstore](https://www.freedesktop.org/software/systemd/man/latest/systemd-pstore.service.html)
- `coredumpctl` lists application crashes and supports `--json`. — [coredumpctl](https://www.freedesktop.org/software/systemd/man/latest/coredumpctl.html)
- NVIDIA Xid errors appear in the kernel log as `NVRM: Xid`. — [NVIDIA](https://docs.nvidia.com/deploy/xid-errors/working-with-xid-errors.html)
- NVIDIA's catalogue gives a recommended action per code: 79 "fallen off the bus" = contact support, often PCIe link hardware; 48 = uncorrectable memory error; 63/64 = memory retirement events; some codes only say restart the application. — [Xid catalogue](https://docs.nvidia.com/deploy/xid-errors/analyzing-xid-catalog.html)

**macOS**
- Panic log location has changed: formerly `/Library/Logs/DiagnosticReports`, later near `/var/db/PanicReporter`, and logs may now disappear, so the author advises copying them at once. — [Eclectic Light, April 2025](https://eclecticlight.co/2025/04/15/save-and-read-the-panic-log/)

### Inferences
- **Check: unexpected-restart classifier.** Windows event 41 plus 6008 and volmgr 46. Linux: last boot's journal ends without shutdown messages, then look for pstore or a hardware error. The System log is normally readable by standard users; the Minidump folder normally needs administrator (both unsourced). Usefulness: high.
- **Check: crash timeline with changes.** Put crashes, driver installs, Windows updates, temperature and error counters on one time axis. Given the 70% driver share, "first crash 2 hours after GPU driver X" is probably the most useful single output.
- **Check: repeated hardware crash.** Two or more 0x124, machine-check or all-zero restarts in 30 days: advise backup, then remove overclock/XMP, memory test, cooling, power supply, in that order.
- **Check: crash dumps disabled.** Event 46 or no page file means the next crash will leave no evidence.
- **Check: GPU event rules.** Translate only a short, curated Xid list. The catalogue is aimed at data centres, so soften "contact support" for home users.
- **Linux extras:** failed units with `systemctl --failed`; coredumpctl grouped by program.
- **Privacy:** dumps and logs hold personal data. Read locally, show summaries, do not include them in reports by default.
- Reading a minidump's bug check code and parameters is feasible; naming the guilty driver properly needs symbols, so label any guess as a guess.

### Gaps
- No official LiveKernelEvent code list was found.
- No supported macOS API for panic history was found.
- How often pstore is actually enabled on ordinary PCs is unknown.

## How can a tool tell why a CPU or GPU is throttling, and judge cooling over time?

### Takeaway
GPUs report explicit reasons, on NVIDIA without special rights in most setups. Intel CPUs report reasons through registers that need root or a kernel driver; plain counters tell you only that throttling happened. Comparing temperature rise per watt under a repeated load is sound physics and appears in vendor patents, but no published alert threshold was found.

### Cited Findings
- NVML reasons are a bit mask: 0x4 software power cap; 0x20 software thermal (core or memory over maximum operating temperature); 0x40 hardware thermal; 0x80 external power brake, for example from the power supply; 0x8 hardware slowdown (too hot, power brake or power draw too high, and possibly just a state change); 0x1 idle. Hardware slowdown cuts clocks by a factor of 2 or more. — [nvml.h in NVIDIA/go-nvml](https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h)
- The same header names newer bits: 0x100 display clock, 0x200 board limit, 0x400 reliability. — [nvml.h](https://github.com/NVIDIA/go-nvml/blob/main/gen/nvml/nvml.h)
- AMD GPUs: the driver's `gpu_metrics` structures carry an ASIC-independent `indep_throttle_status`. — [kgd_pp_interface.h](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/include/kgd_pp_interface.h). Its bits separate power (PPT, bits 0-3), current (TDC/EDC, bits 16-22), temperature (from bit 32, including hotspot, memory and voltage regulator) and PROCHOT (46-47). — [amdgpu_smu.h](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/pm/swsmu/inc/amdgpu_smu.h)
- Intel GPUs: read-only sysfs files `throttle_reason_pl1`, `pl2`, `pl4`, `thermal`, `prochot`, `ratl`, `vr_thermalert`, `vr_tdc`. — [i915 source](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/i915/gt/intel_gt_sysfs_pm.c)
- Intel CPUs have limit-reason registers 0x64F (package/core) and 0x690 (some models), and thermal status 0x19C/0x1B1 with PROCHOT and power-limit bits. — [msr-index.h](https://github.com/torvalds/linux/blob/master/arch/x86/include/asm/msr-index.h). Bit 0 is PROCHOT, 1 thermal, 10 PL1, 11 PL2; bit 16 is a PROCHOT log that stays set until cleared. — [Intel manual mirror](https://xem.github.io/minix86/manual/intel-x86-and-64-manual-vol3/o_fe12b1e2a880e0ce-1480.html) (search extract; varies by model)
- Newer Intel platforms: a kernel driver exposes reasons in debugfs under the names FREQUENCY, CURRENT, POWER, THERMAL, PLATFORM and others, including PLATFORM_PROCHOT. — [plr_tpmi.c](https://github.com/torvalds/linux/blob/master/drivers/platform/x86/intel/plr_tpmi.c)
- turbostat, which reads these registers, must run as root or with specific capabilities. — [turbostat manual](https://man.archlinux.org/man/turbostat.8)
- Linux CPU energy counters (`energy_uj`) are readable by root only. — [powercap source](https://github.com/torvalds/linux/blob/master/drivers/powercap/powercap_sys.c)
- AMD `Tctl` is a control value on an arbitrary scale, not a real temperature; use `Tdie` where given. — [k10temp docs](https://github.com/torvalds/linux/blob/master/Documentation/hwmon/k10temp.rst)
- macOS: `pmset -g therm` shows thermal limits on CPU speed, but not on all platforms. — [pmset manual](https://keith.github.io/xcode-man-pages/pmset.1.html). `powermetrics` shows thermal pressure and estimated power; its manual warns the power values may be inaccurate and should not be used to compare devices. — [powermetrics manual](https://keith.github.io/xcode-man-pages/powermetrics.1.html)
- Dell patent US9690339: compute thermal resistance from running measurements, alert past a threshold, suggest cleaning dust. Google Patents lists it as active to April 2035. — [US9690339B2](https://patents.google.com/patent/US9690339B2/en)
- HP patent US10725509: run a fixed benchmark and compare temperature and time with a reference. Listed as "Expired - Fee Related". — [US10725509B2](https://patents.google.com/patent/US10725509B2/en)
- Popular sources disagree on whether paste itself degrades or is slowly displaced ("pump-out"), and say dust is often the commoner cause. — [Ctrl blog](https://www.ctrl.blog/entry/repaste-thermal-compound/), [BGR](https://www.bgr.com/2309851/how-long-does-gpu-thermal-paste-last/) (search extracts)

### Inferences
- **Check: "why is it slow" panel.** Record time spent in each reason, not just the current one. Translate: power cap = normal on a GPU at full load; thermal = cooling; power brake = power supply or cabling; CPU PROCHOT while the CPU is cool = another component or, on laptops, the charger. Being power-limited must not raise an alarm.
- **Fallback without root:** clock below base, plus temperature near its limit = probably thermal; plus steady package power at a constant value = probably power limit. Label as an estimate.
- **Check: cooling score.** Proposed method: thermal resistance R = (chip temperature - room or intake temperature) / package watts, taken only when load, power and temperature have been steady for several minutes. Store with fan speed and power level; compare like with like.
  - Without a room sensor, use temperature after a cold start, a motherboard intake sensor, or user input; otherwise season changes look like dirt. Water cooling needs longer to settle.
  - Use the existing stability test as the repeatable load, monthly, with the first runs as baseline.
  - Starting threshold to tune: warn at a sustained 15-20% rise in R at similar fan speed over at least three runs. This figure is the researcher's guess, not from a source.
  - Separating causes (reasoned, not sourced): high R from the first second of load suggests paste or mounting; slow drift with normal initial jump suggests dust, airflow or a fan. A growing hotspot-to-edge gap on a GPU suggests paste. Word as "likely".
  - Fan at 0 rpm or below its former speed at the same duty setting is a simpler and stronger check.
- **Patent caution:** the US9690339 claims resemble a thermal-resistance alert. This is not legal advice; the coordinator may want to flag it to the user before a commercial or US release.

### Gaps
- No controlled study of dust or paste ageing in C/W for desktop PCs, and no validated threshold, was found.
- No documented unprivileged Windows source for CPU throttle reasons was found.
- No equivalent of Intel's CPU limit-reason registers was researched for AMD Ryzen CPUs.

## What battery, sleep, PCIe, memory, refresh-rate and disk-space checks catch common misconfigurations?

### Takeaway
Memory below its rated speed, a monitor stuck at 60 Hz and laptop drain in sleep are cheap to check and have clear fixes. Microsoft publishes ready-made colour thresholds for sleep drain. Memory and PCIe checks need care to avoid false alarms.

### Cited Findings
**Battery and sleep**
- `powercfg /batteryreport` and `/sleepstudy` support XML output. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/powercfg-command-line-options)
- SleepStudy needs administrator. Its rules: red at 1% per hour drain or more, or below 80% of time in deepest idle; the next band at 0.33% to 1% per hour or 80% to 94%; green otherwise. Sessions under 2 minutes are not graded. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-sleepstudy)
- Linux: `/sys/power/suspend_stats/` has success and failure counts, last failed step, and `last_hw_sleep`, `total_hw_sleep`, `max_hw_sleep` in microseconds. — [kernel ABI](https://github.com/torvalds/linux/blob/master/Documentation/ABI/testing/sysfs-power)
- Linux batteries expose `cycle_count` and, where supported, `charge_control_end_threshold`. — [kernel ABI](https://github.com/torvalds/linux/blob/master/Documentation/ABI/testing/sysfs-class-power)
- macOS: `pmset -g log` gives sleep and wake history; `pmset -g assertions` shows what blocks sleep. — [pmset manual](https://keith.github.io/xcode-man-pages/pmset.1.html)
- Apple designs Mac laptop batteries to keep up to 80% of capacity at the rated cycle count and lists cycle limits by model. — [Apple, Nov 2026](https://support.apple.com/en-us/102888)
- Stored a year at 25 C, lithium-ion keeps about 96% at 40% charge but 80% at full charge; at 40 C, 85% and 65%. Above 30 C counts as elevated. — [Battery University](https://www.batteryuniversity.com/article/bu-808-how-to-prolong-lithium-based-batteries) (industry education site, not a study)

**Memory**
- Boards start memory at standard JEDEC speeds; XMP/EXPO must be enabled. — [Corsair](https://www.corsair.com/explorer/diy-builder/memory/how-to-enable-xmpexpo-in-bios/). Example: a 6000 MT/s kit showing 4800. A four-module set may not run its profile. — [NZXT](https://support.nzxt.com/hc/en-us/articles/44531476313115-Why-is-my-RAM-speed-lower-than-expected) (both search extracts; vendors sell memory)
- AMD: overclocking outside published specifications voids the AMD product warranty, even when enabled through AMD hardware or software. — [AMD EXPO](https://www.amd.com/en/products/processors/technologies/expo.html)
- Windows: `Win32_PhysicalMemory` has `Speed` and `ConfiguredClockSpeed`; the latter is 0 if unknown. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/cimwin32prov/win32-physicalmemory)
- Linux: systemd's udev helper publishes `MEMORY_DEVICE_n_SPEED_MTS` and `_CONFIGURED_SPEED_MTS`. — [dmi_memory_id.c](https://github.com/systemd/systemd/blob/main/src/udev/dmi_memory_id/dmi_memory_id.c). Confirmed on the test machine: `udevadm info /sys/class/dmi/id` showed both without root, while the raw DMI table is root-only.

**PCIe, display, disk**
- The Linux kernel itself logs when a device's PCIe bandwidth is "limited by" a slower or narrower link, naming the limiting device. — [pci.c](https://github.com/torvalds/linux/blob/master/drivers/pci/pci.c)
- Windows does not always switch to a new monitor's maximum refresh rate. — [Newegg Insider](https://www.newegg.com/insider/?p=92939). A cable or port can also limit it. — [BenQ](https://www.benq.com/en-us/knowledge-center/knowledge/144hz-gaming-monitor-for-gameplay-setting.html) (both search extracts)
- `EnumDisplaySettingsEx` returns the current mode and all modes, with `dmDisplayFrequency`; by default only modes the monitor supports. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumdisplaysettingsexw)
- Microsoft recommends 10-15% free disk space when troubleshooting stop errors. — [Microsoft Learn](https://learn.microsoft.com/en-us/troubleshoot/windows-client/performance/stop-code-error-troubleshooting)

### Inferences

| Check | Rule | Rights | Usefulness and false-alarm risk |
|---|---|---|---|
| Sleep drain | Microsoft's 0.33% and 1% per hour bands on all OSes; can be computed by logging charge before and after sleep | None for own logging; admin for SleepStudy | High on laptops |
| Linux deep sleep missed | `last_hw_sleep` far below suspend time | Reading normally needs none | High on recent laptops; hide if unsupported |
| Battery wear | Full charge below 80% of design capacity | None | High; already partly present |
| Always full and hot | Mostly at 100%, on mains, above 30 C: suggest a charge limit if the device has one | None | Moderate |
| Memory speed | Configured below Speed = clear. If equal, compare with the rated speed in the part number | None on Windows (expected) or via udev | High, but firmware often reports the default speed in both fields, so equality proves nothing |
| Mixed or single memory module | One module, or different sizes/speeds | None | Moderate; slot layout varies |
| PCIe width | Maximum width under load below what both ends support | None on Linux sysfs | Moderate. Check **under load only**: links slow down when idle. Many slots are wired x4 or x8 by design |
| Refresh rate | Current below highest offered at the same resolution | None | High on desktops; laptops may lower it on battery on purpose |
| Disk space | System volume under 10-15%, plus days until full from the trend | None | High |

- Suggesting XMP/EXPO must come with the warranty and stability note, and should be withheld if the PC has recent crashes or memory errors: the crash study found overclocking raised memory failures fourfold (that study concerned CPU overclocking).

### Gaps
- No independent figures were found for how many PCs run with XMP/EXPO off or at the wrong refresh rate; the evidence is vendor support content.
- No Microsoft threshold for sleep drain on older S3 laptops was found; applying the modern-standby bands is an extension.
- macOS and Linux (Wayland/X11) refresh-rate sources were not researched.

## Are there existing "PC health check" tools with rule sets worth learning from?

### Takeaway
Yes: Scrutiny for drive thresholds, fwts for kernel-log rules, fwupd's HSI for explained pass/fail checks, SleepStudy for sleep bands and NVIDIA's Xid catalogue for event-to-action tables. None found covers a home PC across systems with plain-language fixes.

### Cited Findings
- **fwts** (Firmware Test Suite): over fifty tests; its `klog` test scans the kernel log for BIOS, ACPI and UEFI errors and rates them, for example `FAILED [MEDIUM] KlogAcpiMultipleMadt`. — [klog reference](https://wiki.ubuntu.com/FirmwareTestSuite/Reference/klog), [example output](https://lists.ubuntu.com/archives/fwts-devel/2016-July/008305.html) (search extracts). Its patterns are stored as JSON tables, and it can scan a saved log. — [fwts manual](https://manpages.ubuntu.com/manpages/noble/man1/fwts.1.html)
- **fwupd HSI**: each attribute has an explanation, impact, possible results and resolution. — [HSI spec](https://fwupd.github.io/libfwupdplugin/hsi.html)
- **Scrutiny**: thresholds from observed failure rates, user overrides, MIT licence. — [GitHub](https://github.com/AnalogJ/scrutiny)
- **hw-probe** (Linux): judges whether devices work by analysing logs, then uploads to a public database with a permanent link. Its authors say removal of private data may fail in edge cases. — [README](https://github.com/linuxhw/hw-probe/blob/master/README.md)
- **powercfg /energy** (Windows): checks for common energy and battery-life problems over 60 seconds by default, with XML output. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/powercfg-command-line-options)
- **NVIDIA Xid catalogue**: maps each code to an immediate and a follow-up action. — [NVIDIA](https://docs.nvidia.com/deploy/xid-errors/analyzing-xid-catalog.html)

### Inferences
- Use one rule format for every check: what was measured, evidence, severity, confidence, likely cause, suggested fix, source link, rights needed, and "could not check" as a separate result from "passed". HSI is the best model.
- Keep rules in a data file so users can add or silence them, as fwts and Scrutiny do.
- hw-probe is the counter-example on privacy: keep everything local.
- **Suggested priority** (value against effort; researcher's judgement):
  1. SMART trend alerts with real failure rates and honest wording
  2. Unexpected-restart classifier and crash timeline with driver changes
  3. Windows blocked-driver events, Secure Boot certificate status, Linux `old_microcode`
  4. fwupd and Windows Update search (search only, on request)
  5. Memory speed, refresh rate and disk-space checks
  6. Throttle-reason history for AMD and Intel GPUs, and time-in-reason for NVIDIA
  7. Sleep drain
  8. Cooling score from C/W over time (most novel, least proven)
  9. Slow-drive detection from latency history

### Gaps
- fwts's licence was not confirmed; check it before copying patterns.
- Commercial tools (vendor assistants, HWiNFO, OCCT and similar) were not reviewed.
- Android was not covered by the questions or this research.
