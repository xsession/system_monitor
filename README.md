# System Monitor

Shows what your computer's hardware is doing, checks its drivers, tests its stability and compares benchmarks. One small program for Windows, Linux and macOS, plus an Android app. The dashboard opens in your browser and nothing leaves your machine.

- **Sensors:** temperatures, clocks, voltages, power, fans, load, memory, drives, network and battery, with lowest, highest and average values
- **Graphs and export:** plot any sensors together; save data as CSV, Excel, JSON, JSON Lines, TSV or Markdown, and charts as PNG or SVG
- **Tests and benchmarks:** CPU, RAM, GPU and GPU memory tests that verify every result, stop at a temperature limit, and compare runs with different settings
- **Driver scan:** which device uses which driver and version, what is wrong, and how to fix it
- **Alerts and logging:** thresholds on any sensor, CSV logs, a Prometheus endpoint

## Start

Download an installer from the [releases page](https://github.com/xsession/system_monitor/releases), or build it with [Rust](https://rustup.rs):

```sh
cargo run --release
```

The dashboard opens at <http://127.0.0.1:8642>.

## Documentation

<https://xsession.github.io/system_monitor/>, or read the [docs folder](docs/index.md).
