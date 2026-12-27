# Driver scan

The Drivers page lists every device with its driver and version. Problems come first, each with a suggested fix. The scan only reads; it never changes your system. Run a suggested command yourself once you know what it does.

| Status | Meaning |
| --- | --- |
| Failed | The driver or device does not work |
| No driver | The device needs a driver and has none |
| Attention | It works, but something should be done, such as a restart |
| Note | Worth knowing; nothing to fix |
| OK | Working |

## What is checked

=== "Windows"

    - The problem code Device Manager keeps for each device
    - Driver version, date, maker and signature

=== "Linux"

    - PCI and USB devices without a driver, and whether the kernel has one
    - Driver errors in the kernel log, including missing firmware and NVIDIA Xid errors
    - Extra modules (DKMS) that were not built for the running kernel
    - An NVIDIA driver that was updated but not loaded
    - Pending restarts, and driver updates from apt
    - USB devices your user may not open
    - A laptop without a touchpad, and PCIe cards that use fewer lanes than they could

    Older kernel messages may be gone, so a clean log does not prove that nothing ever failed.

=== "macOS"

    - Third-party kernel and system extensions, and whether they wait for your approval

    Drivers for built-in hardware are part of macOS and are not listed.

=== "Android"

    Android does not let apps list drivers.

## From the command line

```sh
system-monitor drivers --problems
```

`--json` prints the full result for scripts.

## Look for updates

**Look for updates** on the Drivers page, or `system-monitor updates`, asks the system's own update service for newer drivers and firmware. It never installs anything, and it only runs when you ask.

| System | Source | Goes online |
| --- | --- | --- |
| Windows | Windows Update, including optional drivers. Can take some minutes | Yes, to Microsoft |
| Linux | fwupd for firmware; apt or pacman for driver packages | No, it uses the lists your system fetched last |
| macOS | Software Update | Yes, to Apple |

Windows Update is often behind the makers of graphics cards. System Monitor does not look at their sites, because NVIDIA's terms forbid automated access.

Firmware updates can go wrong. Keep the PC plugged in, and do not switch it off meanwhile.
