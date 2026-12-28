# System Monitor

Shows what your computer's hardware is doing, checks its drivers, tests its stability and compares benchmarks. One small program for Windows, Linux and macOS, plus an Android app. The dashboard opens in your browser and nothing leaves your machine unless you set up notifications or Home Assistant, look for updates, or connect an AI model that runs elsewhere.

- **Sensors:** temperatures, clocks, voltages, power, fans, load, memory, drives, network and battery, with lowest, highest and average values
- **Graphs and export:** plot any sensors together; save data as CSV, Excel, JSON, JSON Lines, TSV, Markdown or HTML, and charts as PNG or SVG
- **Memory:** a map of the RAM and of every graphics card with who holds what and since when; unload models or end programs
- **Tests and benchmarks:** one-click benchmarks and stress tests; CPU, Linpack, RAM, GPU, GPU memory and drive tests that verify every result, stop at a temperature limit, run on a schedule, and compare runs with different settings
- **Driver scan:** which device uses which driver and version, what is wrong, and how to fix it
- **Network and security:** which program or container talks to whom, locally or through a chosen VPN, with live checks for weak spots, malware and break-ins
- **Disks:** what takes the space, which folders grow and how fast, and a search for bad sectors that only reads
- **Health:** drives that are about to fail, what slows the PC down, what is set up badly, and what happened before a crash
- **Assistant and MCP server:** ask about the PC in your own words, with a local model or Claude, or connect it to Claude Code, LM Studio and other AI programs
- **Home Assistant and your own scripts:** send sensors over MQTT, and add values from any program
- **Alerts and logging:** thresholds on any sensor, messages to your phone or chat, months of history, CSV logs, a Prometheus endpoint, sensors of other PCs

![The dashboard](docs/assets/tutorial/overview.png)

## Start

Download an installer from the [releases page](https://github.com/xsession/system_monitor/releases), or build it with [Rust](https://rustup.rs):

```sh
cargo run --release
```

The dashboard opens at <http://127.0.0.1:8642>. To have it in a window of its own, run `./starter-electron.sh`, or `starter-electron.bat` on Windows. This needs [Node.js](https://nodejs.org) 22.12 or newer.

## Documentation

<https://xsession.github.io/system_monitor/>, or read the [docs folder](docs/index.md).

- [Tutorial](docs/tutorial/index.md): learn it step by step, with pictures
- [How it works](docs/theory/index.md): the theory of operation
