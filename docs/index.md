# System Monitor

System Monitor shows what your computer's hardware is doing, checks its drivers, tests its stability and compares benchmarks. It runs on Windows, Linux, macOS and Android.

The program is a single file. It reads the sensors, and serves a dashboard to your own browser at `http://127.0.0.1:8642`. Nothing is sent anywhere, unless you set up [notifications](alerts.md#phone-and-chat) or [Home Assistant](home-assistant.md), [look for updates](drivers.md#look-for-updates), or connect an [AI model](assistant.md#what-leaves-the-pc) that runs elsewhere.

[![The Overview page of the dashboard](assets/tutorial/overview.png)](assets/tutorial/overview.png)

## Where to start

| You want to | Go to |
| --- | --- |
| Learn the program step by step, with pictures | [Tutorial](tutorial/index.md) |
| Understand how it measures, tests and judges | [How it works](theory/index.md) |
| Look up one feature | [Guide](sensors.md) |
| Look up a command, a setting or the API | [Reference](cli.md) |

## What it does

| Page | Use it to |
| --- | --- |
| Overview | See the most important values at a glance |
| [Sensors](sensors.md) | Browse every reading with its lowest, highest and average value |
| [Graphs](graphs.md) | Plot sensors over time and export the data |
| [Memory](memory.md) | See what fills the RAM and the graphics memory, since when, and get it back |
| [Tests](benchmarks.md) | Check stability and compare settings |
| [Projects](projects.md) | Save all that a measurement depends on in one file, and repeat it |
| [Drivers](drivers.md) | Find devices with missing or failing drivers |
| [Network](network.md) | See who uses the network or VPN, and spot weak spots, malware and break-ins |
| [Disks](disks.md) | See what takes the space and how fast it grows, and search for bad sectors |
| [System](system.md) | Read the log, control services, and change settings of the system or the registry |
| [Health](health.md) | Find failing drives, causes of slowdowns, and what led to a crash |
| [Assistant](assistant.md) | Ask about this PC in your own words, or connect it to Claude and other AI programs |
| [Home Assistant](home-assistant.md) | Show this PC's sensors in your smart home |
| [Alerts](alerts.md) | Get told here or on your phone when something is wrong |
| [Hardware](hardware.md) | See what the machine is made of, and all that is known of each device |

## What works where

| | Windows | Linux | macOS | Android |
| --- | --- | --- | --- | --- |
| CPU load and clocks | Yes | Yes | Yes | Clocks only |
| CPU temperature | With [LibreHardwareMonitor](sensors.md#windows) | Yes | Yes | No |
| Fans and voltages | With LibreHardwareMonitor | Yes | No | No |
| CPU power | With LibreHardwareMonitor | As root | No | No |
| NVIDIA GPUs | Yes | Yes | No | No |
| AMD GPUs | With LibreHardwareMonitor | Yes | No | No |
| Drive health (SMART) | With smartctl | With smartctl, as root | With smartctl | No |
| Space by folder and growth | Yes | Yes | Yes | No |
| [Search for bad sectors](disks.md#bad-sectors) | As administrator | Yes | As root, from the command line | No |
| Battery | Yes | Yes | Yes | Yes |
| CPU, memory, GPU and drive tests | Yes | Yes | Yes | Yes |
| Driver scan | Yes | Yes | Extensions only | No |
| Connections and open ports | Yes | Yes | Yes | No |
| [Security checks](network.md#live-checks) | Some | Most | Some | No |

Coming from another program? See how it [compares with HWiNFO and OCCT](compared.md).

Next: [install it](install.md), then take the [tutorial](tutorial/index.md).
