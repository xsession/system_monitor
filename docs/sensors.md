# Sensors

The Sensors page lists every reading, grouped by device. **Limit** is the maximum the hardware itself declares. Tick a sensor to plot it on the [Graphs](graphs.md) page.

**Reset min, max and average** starts the statistics over, for example just before you launch a game.

**Start logging** writes all sensors to a CSV file, one row per reading, until you stop it. The page shows where the file is.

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
