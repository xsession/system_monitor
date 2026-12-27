---
name: pc-alerts
description: Set up warnings for sensors, and explain alerts that came. Use when the user wants to be told about something.
---

# Set up a warning

1. `alerts`: is there already a rule for it?
2. `sensors` to find the exact id. Look at `now`, `highest` and `limit`.
3. Choose a value that the sensor does not reach normally: between `highest` and `limit`.
4. `alert_add` with a `name` that says what is wrong. Use `for_seconds` = 10 or more, so that a short peak does not warn.

Units: temperature in °C, load in percent, data in bytes, fans in RPM.

# Explain an alert

`alerts` gives `latest_events` with the time, the value and the busiest programs. For the course around it, use `history`.

# Phone and chat

Messages to a phone or chat are set in the settings file, not by you. `docs` with `page` = `alerts` says how.

# Report

Say when it will warn, and how far the sensor is from that now. To remove a rule: `alert_remove` with its exact name.
