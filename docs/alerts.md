# Alerts

An alert fires when a sensor stays above or below a value, or stops reporting, for a set time. It can also fire when a count grows, or when a fan stands still while the PC is hot. It clears after the value has been fine for just as long, so a value hovering at the threshold does not cause a stream of alerts.

Active alerts appear at the top of every page. The Alerts page keeps the last 200 events, with the programs that were busiest at the time. Tick **tell me with a desktop notification** to hear about new alerts while the dashboard is open in the background.

## Built-in rules

| Rule | Condition |
| --- | --- |
| The processor reported a hardware fault | Any [machine check](sensors.md#hardware-errors) since the PC started |
| The memory has errors | Any error that ECC memory could not correct |
| CPU is very hot | Above 95 °C for 10 seconds |
| GPU is very hot | Above 88 °C for 10 seconds |
| Drive is hot | Above 70 °C for 30 seconds |
| Disk is almost full | More than 95 % in use |
| A drive predicts its own failure | At once |
| A drive reports a critical condition | At once |
| A drive has new errors | Whenever its count of errors and bad sectors grows |
| Another PC stopped answering | No answer for 60 seconds |
| Possible malware or break-in | Any red finding of the [live checks](network.md#live-checks) |
| A fan stands still while it is hot | For 60 seconds. Only a fan that was turning before, and only when the processor is at 70 °C or the GPU at 65 °C |

Turn them off or delete them if they do not suit your hardware.

The rules also watch your [other PCs](sensors.md#other-pcs).

Rules you saved with an older version stay as they are, with one exception: the rules for hardware faults, memory errors and malware now cover other PCs too, unless you changed them. To get all current rules, delete `alerts.json` from the [data folder](settings.md#data-folder).

After a restart, alerts that were already up are not sent again.

A sleeping drive is silent on purpose, so "stops reporting" ignores drive health sensors.

## Phone and chat

Add one or more of these to the [settings file](settings.md), restart, and press **Send a test** on the Alerts page:

```toml
# The free ntfy app: subscribe to the same topic on your phone.
# Whoever knows the topic can read along, so make it long and random.
[[notify]]
service = "ntfy"
url = "https://ntfy.sh/k7Qx2mB9vTz4"

[[notify]]
service = "gotify"
url = "https://gotify.example.org"
token = "app-token"

[[notify]]
service = "discord"
url = "https://discord.com/api/webhooks/..."

[[notify]]
service = "telegram"
token = "123456:bot-token"
chat = "987654321"

# Anything else: receives JSON with title, text and events
[[notify]]
service = "webhook"
url = "http://192.168.1.5:9000/alerts"
```

`token` also works for ntfy and webhooks that need one. `name = "office PC"` puts a name before the title, to tell several PCs apart.

Messages contain the rule, the sensor, its value and the busiest programs. If a service cannot be reached, the monitor keeps trying for 6 hours. Addresses with `https` need the `curl` program, which Windows 10, macOS and most Linux systems include.

To leave program names out, set `record_programs = false`. That also keeps them out of the history.

These entries can only be set in the settings file, because they contain secrets.

## Run a program

Set [`alert_command`](settings.md) to start a program when an alert is raised or cleared. It gets the details in environment variables:

| Variable | Content |
| --- | --- |
| `SYSTEM_MONITOR_STATE` | `raised` or `cleared` |
| `SYSTEM_MONITOR_RULE` | Name of the rule |
| `SYSTEM_MONITOR_SENSOR` | Device and sensor |
| `SYSTEM_MONITOR_VALUE` | Current value |
| `SYSTEM_MONITOR_THRESHOLD` | Threshold |

For example, a desktop notification on Linux:

```sh
#!/bin/sh
notify-send "$SYSTEM_MONITOR_RULE" "$SYSTEM_MONITOR_SENSOR: $SYSTEM_MONITOR_VALUE ($SYSTEM_MONITOR_STATE)"
```

The command can only be set in the settings file, never through the dashboard.
