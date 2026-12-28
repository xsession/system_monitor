# Compared with HWiNFO and OCCT

System Monitor covers most of what these two programs do, on more systems, but not everything. This page says which is which. It was written in December 2026 from the makers' own pages, for HWiNFO 8.70 and OCCT 18.

## Monitoring and information

| Feature | Here |
| --- | --- |
| Live sensors with lowest, highest and average | Yes |
| Rename, correct, hide and calculate sensors | Yes, on the [Sensors](sensors.md) page |
| Graphs, logging, alerts that start a program | Yes |
| Alerts on a phone or in a chat | Yes, see [Alerts](alerts.md#phone-and-chat) |
| History over weeks, with the programs that were busy | Yes, see [Graphs](graphs.md#history) |
| Hardware inventory: CPU, board, memory modules, monitors, PCI Express, USB, sound, network | Yes, with less detail than HWiNFO |
| Report files | HTML, plus JSON from the command line. No XML |
| Web server with an API, Prometheus | Yes, no time limit |
| Sensors of other PCs | Yes, see [other PCs](sensors.md#other-pcs) |
| Small window on top of others | Yes, in Chrome, Edge and other Chromium browsers |
| Overlay inside full-screen games, frame rates | No |
| Tray icons, shared memory for gadgets | No. Gadgets can use the [API](api.md) |
| Motherboard chips on Windows | Through LibreHardwareMonitor. Reading them directly takes a signed kernel driver |
| Driver problems and fixes | Yes. Neither of the two does this |
| Drive failure signs, causes of slowdowns, crash timeline | Yes, see [Health](health.md) |
| Space by folder, growth over time, search for bad sectors | Yes, see [Disks](disks.md) |
| Connections per program and VPN, signs of malware and break-ins | Yes, see [Network and security](network.md). Neither of the two does this |
| Questions in your own words, and a server for AI programs | Yes, with a model of your choice, see [Assistant](assistant.md) |
| Frame times | Yes, from MangoHud and PresentMon [recordings](benchmarks.md#frame-times). No overlay in games |
| Driver and firmware updates | Finds them, see [Drivers](drivers.md#look-for-updates). Does not install them |
| Fan control | No. A fan left at a low speed after a crash can damage hardware |

## Tests

| Feature | Here |
| --- | --- |
| CPU, CPU + RAM, Linpack, memory, GPU, GPU memory, storage, power, combined | Yes |
| Steady, variable and switching load | Yes, for CPU and GPU |
| Chosen cores, core by core | Yes, for the CPU test |
| Several GPUs at once | Yes |
| Monitoring only, or around another program | Yes, `system-monitor watch` |
| Schedules | Yes |
| Cache and memory latency and bandwidth, drive benchmark | Yes |
| Errors reported by the hardware (machine checks, ECC, WHEA) | Yes |
| Comparison of runs, over time too | Yes |
| 3D scenes, NPU tests | No. The GPU tests use compute shaders, so they do not load the parts that draw triangles |
| Certificates, online leaderboards | No. They need an online service that vouches for results |
| Overclocking | No |
| PDF reports | Print the HTML report from your browser |
