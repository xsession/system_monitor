# Sensors

The Sensors page lists every reading, grouped by device. **Limit** is the maximum the hardware itself declares. Tick a sensor to plot it on the [Graphs](graphs.md) page.

**Reset min/max** starts the statistics over, for example just before you launch a game.

**Start logging** writes all sensors to a CSV file, one row per reading, until you stop it. The status bar shows where the file is.

**Hold** freezes the figures so you can read them; recording goes on. **Float** opens the plotted sensors in a small window, which Chromium browsers keep on top of everything else.

## Your own names and sensors

Click a sensor to see its last five minutes, and to give it another name, correct its value or hide it. A corrected value is the measured one times a factor, plus an offset. Alerts, logs and exports use the corrected value.

A **calculated sensor** is the highest, lowest, average or sum of several others, or the first one minus the rest. Tick the sensors, give it a name and add it. "Water temperature minus room temperature" is a typical use.

## Hardware errors

These counters should stay at zero:

| Sensor | Meaning |
| --- | --- |
| Machine check exceptions | The processor found a fault in itself, its caches or its memory path |
| Memory errors | Found by ECC memory. Corrected ones are an early warning |
| PCI Express errors, corrected | A link had to resend data. A few are normal; many point to a bad slot, riser or cable |
| Hardware errors logged | Windows: events from WHEA, checked once a minute |

A [test](benchmarks.md) fails when a machine check, memory or WHEA error appears while it runs.

## Other PCs

Start System Monitor on the other PC [with an address and a token](cli.md#use-it-from-another-device), then add it to the [settings](settings.md) here:

```toml
[[remotes]]
name = "nas"
url = "http://192.168.1.20:8642"
token = "a-long-random-secret"
```

Its sensors appear among your own, under its name. You can plot them, log them and set alerts on them.

If a sensor exists but cannot be read, the Overview page says why.

## Windows

Windows does not let ordinary programs read motherboard chips. [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) has the driver for that, and System Monitor reads its values:

1. Install and start LibreHardwareMonitor as administrator.
2. In its **Options** menu, turn on the remote web server.

Its sensors appear within 15 seconds. If you changed its port, set [`lhm_url`](settings.md).

NVIDIA GPUs work without it.

## Linux

Readings come from the kernel. Two need root:

- **CPU power.** The kernel keeps the energy counters root-only because they can leak secrets to other programs.
- **Drive health.** Install `smartmontools` as well.

```sh
sudo system-monitor
```

If your motherboard's fans and voltages are missing, `sudo sensors-detect` from the `lm-sensors` package finds the kernel module that provides them.

## macOS

Temperatures, battery, load, memory, drives and network are available. Install `smartmontools` for drive health.

## Other tools

[Prometheus](https://prometheus.io) can collect everything from [`/metrics`](api.md#prometheus).
