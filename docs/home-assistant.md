# Home Assistant

System Monitor can send sensors to Home Assistant through an MQTT broker. They appear there by themselves, as one device.

You need the [MQTT integration](https://www.home-assistant.io/integrations/mqtt/) in Home Assistant. Then add this to the [settings file](settings.md) and restart the monitor:

```toml
[mqtt]
host = "homeassistant.local"
user = "system-monitor"
password = "..."
```

| Setting | Meaning | If absent |
| --- | --- | --- |
| `port` | Port of the broker | `1883` |
| `name` | What this PC is called in Home Assistant | Its host name |
| `seconds` | Time between two messages, at least 5 | `30` |
| `sensors` | Sensor ids to send; `*` matches anything | See below |
| `prefix` | Home Assistant's discovery prefix | `homeassistant` |

By default it sends a handful of sensors: processor and GPU load and temperature, memory, disk space, battery, drive health, and [your own](sensors.md#values-from-your-own-scripts) and calculated sensors. To choose others, copy their ids from the Sensors page:

```toml
sensors = ["cpu/load", "nvidia/*/power", "hwmon/*/fan*"]
```

At most 200 are sent. When the PC is off or asleep, Home Assistant shows them as unavailable.

It only sends. Nothing on this PC can be controlled through MQTT.

!!! warning
    The connection is not encrypted, so others on the same network could read the password and the values. Use it on your home network only, with a broker user made for this purpose.

If nothing arrives, the Overview page says why.
