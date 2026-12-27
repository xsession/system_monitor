# Settings

Settings are optional. Create `config.toml` here:

| System | Folder |
| --- | --- |
| Windows | `%APPDATA%\system-monitor` |
| Linux | `~/.config/system-monitor` |
| macOS | `~/Library/Application Support/system-monitor` |

```toml
# Milliseconds between readings (250 to 60000)
interval_ms = 1000

# Readings to remember for graphs
history = 3600

# Sources to turn off
disable = ["smart"]

# LibreHardwareMonitor's web server; on by default on Windows
lhm_url = "http://127.0.0.1:8085/data.json"

# Program to start when an alert is raised or cleared
alert_command = "/home/me/bin/notify.sh"

# Folder for logs, saved runs and alert rules
data_dir = "/home/me/monitor-data"
```

A misspelled setting is reported when the program starts.

## Sources

| Name | Reads |
| --- | --- |
| `system` | CPU load and clocks, memory, network, volumes, programs |
| `battery` | Battery |
| `nvidia` | NVIDIA GPUs. Turn it off if it keeps a laptop's GPU awake |
| `smart` | Drive health, every two minutes. Sleeping drives are not woken |
| `lhm` | LibreHardwareMonitor |
| `hwmon` | Linux: temperatures, fans, voltages |
| `rapl` | Linux: CPU power and throttling |
| `disk-io` | Linux: drive activity |
| `drm` | Linux: AMD and Intel GPUs |
| `components` | Windows and macOS: temperatures from the system |

## Data folder

By default: `%LOCALAPPDATA%\system-monitor` on Windows, `~/.local/share/system-monitor` on Linux, and `~/Library/Application Support/system-monitor` on macOS. Started with `sudo`, the program uses root's folders.
