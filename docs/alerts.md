# Alerts

An alert fires when a sensor stays above or below a value for a set time. It clears after the value has been fine for just as long, so a value hovering at the threshold does not cause a stream of alerts.

Active alerts appear at the top of every page. The Alerts page keeps the last 200 events until the monitor stops. Tick **tell me with a desktop notification** to hear about new alerts while the dashboard is open in the background.

## Built-in rules

| Rule | Condition |
| --- | --- |
| The processor reported a hardware fault | Any [machine check](sensors.md#hardware-errors) since the PC started |
| The memory has errors | Any error that ECC memory could not correct |
| CPU is very hot | Above 95 °C for 10 seconds |
| GPU is very hot | Above 88 °C for 10 seconds |
| Drive is hot | Above 70 °C for 30 seconds |
| Disk is almost full | More than 95 % in use |

Turn them off or delete them if they do not suit your hardware.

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
