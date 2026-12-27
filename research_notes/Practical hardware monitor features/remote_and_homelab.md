# Remote, multi-machine and homelab monitoring features

Read 2026-12-27. "+N" = thumbs-up count on the GitHub issue, read that day from the GitHub API. "(old)" = the request was opened more than about two years ago. Reaction counts favour old issues and large projects, so compare them within a project, not between projects.

## 1. What do these tools offer that users value, and what do the most-upvoted issues ask for?

### Takeaway
The strongest repeated requests are disk health (SMART, ZFS), alerts for services and containers, custom values from a file or command, grouping/labelling of machines and sensors, longer or custom time ranges, and an access-controlled or public view. Home Assistant is the most-named favourite application among surveyed self-hosters.

### Cited Findings
**Beszel** (hub + agent, Go, about 28,500 stars, v0.21.2 of 2026-11-12) — [repo](https://github.com/henrygd/beszel), [releases](https://github.com/henrygd/beszel/releases)
- Features named in the readme: configurable alerts for most metrics, Docker stats, network monitoring from agents, SMART, multi-user, OAuth, automatic backups, temperature, fan speed (Linux), GPU, battery, ZFS — [readme](https://github.com/henrygd/beszel)
- Top requests since completed: Proxmox VM/LXC stats [+82](https://github.com/henrygd/beszel/issues/281); ZFS pools [+54](https://github.com/henrygd/beszel/issues/1541); SMART [+31](https://github.com/henrygd/beszel/issues/373); tagging/grouping of systems [+30](https://github.com/henrygd/beszel/issues/87); failed-systemd-service alerts [+25](https://github.com/henrygd/beszel/issues/1813); container alerts [+25](https://github.com/henrygd/beszel/issues/716); hardware temperature [+22](https://github.com/henrygd/beszel/issues/20); TCP/ICMP/HTTP service checks [+20](https://github.com/henrygd/beszel/issues/902)
- Top requests still open: custom values [+29](https://github.com/henrygd/beszel/issues/337); custom time slot for graphs [+21](https://github.com/henrygd/beszel/issues/532); reboot-required detection [+18](https://github.com/henrygd/beszel/issues/512); public dashboard [+15](https://github.com/henrygd/beszel/issues/613); UPS via apcupsd [+14](https://github.com/henrygd/beszel/issues/355); polling interval [+11](https://github.com/henrygd/beszel/issues/706); sensor aliases [+11](https://github.com/henrygd/beszel/issues/1217); uptime as a stat [+10](https://github.com/henrygd/beszel/issues/881)
- Custom values: the requester proposed a directory of files, one per metric, overwritten by user scripts. The maintainer sketched a YAML file (`CONFIG=/path/config.yml`) with `services` and `charts` using a `cmd` or `file` source. No implementation is visible — [issue 337](https://github.com/henrygd/beszel/issues/337)
- User configuration is by environment variables on the agent, with wildcard allow/deny lists: `SENSORS`, `FAN_SENSORS`, `NICS`, `EXTRA_FILESYSTEMS`, `SERVICE_PATTERNS`, `PRIMARY_SENSOR` (the temperature shown in the all-systems table), `SMART_INTERVAL` (default 1h), `DISK_USAGE_CACHE` (avoids waking sleeping disks) — [env docs](https://beszel.dev/guide/environment-variables)
- 2026 additions: fan RPM, multi-battery, container health alerts with log excerpts, CPU I/O-wait alerts, TLS certificate expiry check, Wi-Fi signal, pending package updates — [releases](https://github.com/henrygd/beszel/releases)
- Outbound heartbeat: `HEARTBEAT_URL`, `HEARTBEAT_INTERVAL` (60 s), `HEARTBEAT_METHOD` (POST default, with JSON listing down systems and triggered alerts). Meant for Uptime Kuma, Healthchecks.io or BetterStack, so the monitor itself is watched without being exposed — [heartbeat docs](https://beszel.dev/guide/heartbeat)

**Uptime Kuma** (about 96,000 stars; 2.5.13 stable and 3.0.0-beta.4, both 2026-12-01) — [releases](https://github.com/louislam/uptime-kuma/releases)
- Open: API [+715](https://github.com/louislam/uptime-kuma/issues/118) (old); remote executors [+419](https://github.com/louislam/uptime-kuma/issues/84) (old); basic user management [+348](https://github.com/louislam/uptime-kuma/issues/128) (old); configurable range of the history bar, 7 to 365 days [+309](https://github.com/louislam/uptime-kuma/issues/1888) (old); monitors from a config file [+93](https://github.com/louislam/uptime-kuma/issues/1354) (old); notification templating [+74](https://github.com/louislam/uptime-kuma/issues/646) (old); downtime duration in notifications [+72](https://github.com/louislam/uptime-kuma/issues/177) (old)
- Completed: scheduled monitoring pause [+146](https://github.com/louislam/uptime-kuma/issues/191) (old); public read-only dashboard [+90](https://github.com/louislam/uptime-kuma/issues/4) (old). Subfolder/base path was closed as not planned [+81](https://github.com/louislam/uptime-kuma/issues/147) (old)

**Netdata**
- Historic top requests, all completed: Windows support [+67](https://github.com/netdata/netdata/issues/92), authentication [+59](https://github.com/netdata/netdata/issues/70), alarms [+30](https://github.com/netdata/netdata/issues/88), long-term charts [+22](https://github.com/netdata/netdata/issues/397) (all old)
- Against cloud steering: disable the cloud sign-in splash [+32, not planned](https://github.com/netdata/netdata/issues/19007); disable the new UI [+29, open](https://github.com/netdata/netdata/issues/15640) (old)

**Glances** (about 34,100 stars; v5.0.0 on 2026-12-05 is a rewrite with per-plugin refresh rates, new REST API, new alerts engine and an MCP server) — [releases](https://github.com/nicolargo/glances/releases)
- Completed requests: Intel GPU [+16](https://github.com/nicolargo/glances/issues/994), ZFS [+14](https://github.com/nicolargo/glances/issues/873), kill a process from the UI [+10](https://github.com/nicolargo/glances/issues/1444), SMART [+7](https://github.com/nicolargo/glances/issues/1288) (all old)

**Scrutiny** (SMART dashboard; v0.11.0 on 2026-12-16) — [repo](https://github.com/AnalogJ/scrutiny)
- Prometheus endpoint [+33, not planned](https://github.com/AnalogJ/scrutiny/issues/74) (old); ZFS [+32, not planned](https://github.com/AnalogJ/scrutiny/issues/171) (old); false alarms from Seagate raw values [+20](https://github.com/AnalogJ/scrutiny/issues/522) (old); acknowledge an error and warn again only if it changes [+12, not planned](https://github.com/AnalogJ/scrutiny/issues/380) (old); group drives by host [+11](https://github.com/AnalogJ/scrutiny/issues/50) (old); SMART self-tests [+13, open](https://github.com/AnalogJ/scrutiny/issues/12) (old)
- It can also notify when a device's expected upload is missed (`on_missed_upload`) — [example config](https://github.com/AnalogJ/scrutiny/blob/master/example.scrutiny.yaml)

**Dozzle** (container logs, v11.6.7 on 2026-12-25)
- Most-upvoted completed request: multi-node support [+11](https://github.com/amir20/dozzle/issues/1608) (old). Its 2026 additions include alerts on log lines, CPU, memory and container events through webhooks or Dozzle Cloud — [releases](https://github.com/amir20/dozzle/releases)

**node_exporter / Grafana Alloy**
- node_exporter: useful sample alert rules [+8, open](https://github.com/prometheus/node_exporter/issues/1397) (old); Android support question [+7, open](https://github.com/prometheus/node_exporter/issues/2611) (old)
- Alloy requests are mostly Kubernetes and pipeline related, e.g. kube-state-metrics [+108](https://github.com/grafana/alloy/issues/474) (old); YAML/JSON configuration [+37](https://github.com/grafana/alloy/issues/326) (old)

**Home Assistant agents**
- HASS.Agent (Windows): top open request is CPU temperature [+8](https://github.com/hass-agent/HASS.Agent/issues/267), with users working around it through LibreHardwareMonitor WMI and performance counters. Release 2.2.0 (2026-01-19) removed the LibreHardwareMonitor library "due to security concerns", so its GPU temperature sensor now always returns 0 — [releases](https://github.com/hass-agent/HASS.Agent/releases)
- Its top closed issues are antivirus detections: [+16](https://github.com/hass-agent/HASS.Agent/issues/355), [+13](https://github.com/hass-agent/HASS.Agent/issues/329), [+12](https://github.com/hass-agent/HASS.Agent/issues/235). LibreHardwareMonitor had the same: [+25](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/issues/1844)
- LibreHardwareMonitor's readme now lists HAWK and PawnIO as its kernel drivers, not WinRing0 — [readme](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor). Microsoft classifies WinRing0 as a vulnerable driver — [Microsoft](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0)
- Go Hass Agent (v14.19.1, 2026-12-12) supports custom sensors from scripts/executables on all platforms, and MQTT sensors and controls — [readme](https://github.com/joshuar/go-hass-agent). 2026 releases added macOS sensors, RAPL CPU power and Nvidia GPU — [releases](https://github.com/joshuar/go-hass-agent/releases). Users complained when Docker virtual interfaces each became a device [+3](https://github.com/joshuar/go-hass-agent/issues/573)

**Audience** (selfh.st 2025 survey, 4,081 responses; my percentages from its [raw data](https://github.com/selfhst/cdn/blob/main/assets/surveys/annual/2025-results.json), presented at [results page](https://selfh.st/survey/2025-results/))
- Systems: Linux 3,317 (81%), Proxmox 1,832 (45%), Home Assistant OS 1,199 (29%), Windows Desktop 373 (9%), Windows Server 232, macOS 199
- 2,548 of 4,064 (63%) run home automation. Home Assistant is the most-named favourite software (588 of 3,678)
- Phone: Android 2,715, iOS 1,295

**Footprint**
- One blogger's idle-memory figures: Beszel 12 MB hub + 8 MB agent, Dozzle 18 MB, Glances+InfluxDB 240 MB, Netdata 320 MB, Grafana+Prometheus 410 MB. The author works for a company selling a managed Beszel image — [dev.to, updated 2026-12-09](https://dev.to/vikasprogrammer/i-tested-7-self-hosted-monitoring-tools-on-a-3-vps-in-2026-heres-the-one-i-kept-aoa)

### Inferences
Candidate features, most suitable first (my ranking):

| Feature | Seen in | Suggested user configuration | Effort |
|---|---|---|---|
| Phone/chat notifications (ntfy, Gotify, Discord, Telegram, webhook) | Beszel, Uptime Kuma, Scrutiny | list of targets + Test button | Low |
| Tiered persistent history | all major ones | on/off, days to keep | Medium |
| Install as service / autostart | Beszel, windows_exporter, Go Hass Agent | `--install-service` | Medium |
| "Machine offline" and "sensor stopped" alerts, with recovery message | Beszel, Scrutiny | per-machine toggle + delay | Low |
| Custom sensors from command or file | Go Hass Agent; most-wanted open in Beszel | name, command/file, unit, interval, timeout | Low |
| Sensor aliases, hide rules, primary sensor per machine | Beszel (partly) | click to rename, wildcards | Low |
| MQTT with Home Assistant discovery | HASS.Agent, Go Hass Agent | broker, user, password, prefix | Medium |
| Quiet hours, acknowledge, duration in message | Uptime Kuma, Beszel | schedule per rule | Low |
| Outbound heartbeat | Beszel | URL + interval | Low |
| SMART health and ZFS state | Scrutiny, Beszel, Glances | interval, excluded disks | Medium/High |
| Failed systemd/Windows service alert | Beszel | name patterns | Medium |
| Simple HTTP/TCP/ping check | Uptime Kuma, Beszel | target, interval | Low/Medium |
| Container stats | Beszel, Dozzle, Glances | socket path | Medium |

- Poor fits: log browsing, status pages, multi-user/OIDC, Kubernetes. They are other products' core and pull away from hardware.
- Custom commands must be defined only in the local config file, never through the web page or API. Beszel's maintainer raised the same security concern about hub-to-agent control ([issue 337](https://github.com/henrygd/beszel/issues/337)).
- Demand for SMART is broad (Beszel, Glances, a whole dedicated tool), but Scrutiny's false-alarm issues suggest alerting on overall health and a few attributes that change, not raw values.
- Bundling a Windows kernel driver carries real antivirus risk.

### Gaps
- Reddit could not be read (HTTP 403; a mirror was unreachable), so there is no direct r/selfhosted or r/homelab evidence here. Issue reactions and the survey stand in for it.
- The survey has no question on monitoring or notification tools.
- IOTstack-style MQTT agents were not examined.
- Most comparison articles found were SEO or affiliate content and were not used.

## 2. How do they store long-term history cheaply?

### Takeaway
All use tiers: fine data for hours or days, averages for months. Beszel's fixed scheme needs only a few hundred rows per machine, which is a good model for a single binary with SQLite.

### Cited Findings
- **Beszel** averages records upward and deletes by type: 1-minute kept 1 hour; 10-minute 12 hours; 20-minute 1 day; 120-minute 7 days; 480-minute 30 days. These are constants in the source — [creation](https://github.com/henrygd/beszel/blob/main/internal/records/records.go), [deletion](https://github.com/henrygd/beszel/blob/main/internal/records/records_deletion.go). Each longer record requires a minimum number of shorter ones (e.g. 9 one-minute records for a 10-minute one), and alert history is trimmed to 200 entries per user once above 250 (same files)
- **Netdata** defaults: per-second 14 days, per-minute 3 months, per-hour 2 years; 1 GiB per tier, whichever limit is hit first; about 4 GiB total including SQLite metadata. Typical on-disk bytes per sample: 0.6, 6 and 18 — [disk and retention](https://learn.netdata.cloud/docs/netdata-agent/resource-utilization/disk-&-retention). Keys: `dbengine tier N retention time` / `retention size` — [database config](https://learn.netdata.cloud/docs/netdata-agent/configuration/database)
- **Uptime Kuma** keeps minute statistics 24 hours and hourly 30 days ([uptime-calculator.js](https://github.com/louislam/uptime-kuma/blob/master/server/uptime-calculator.js)); daily statistics follow the `keepDataPeriodDays` setting, default 365, values below 1 disable deletion ([clear-old-data.js](https://github.com/louislam/uptime-kuma/blob/master/server/jobs/clear-old-data.js)). SQLite is one of its supported databases (same file)
- **Scrutiny** uses InfluxDB: raw 15 days, weekly 9 weeks, monthly 25 months, yearly forever — [DOWNSAMPLING.md](https://github.com/AnalogJ/scrutiny/blob/master/docs/DOWNSAMPLING.md). Its docs warn that databases grow extremely large without downsampling — [InfluxDB troubleshooting](https://github.com/AnalogJ/scrutiny/blob/master/docs/TROUBLESHOOTING_INFLUXDB.md)

### Inferences
- Beszel's scheme is at most about 380 rows per machine per collection (60+72+72+84+90).
- Estimate for this project: 100 sensors with average, minimum and maximum as 4-byte floats is about 1.2 KB per row. 1-minute rows for 7 days (10,080), 10-minute for 90 days (12,960) and hourly for 2 years (17,520) come to roughly 49 MB per machine before SQLite overhead; averages only, about 16 MB. Not measured.
- Store min and max as well as the average: averaging hides temperature peaks, which matter for hardware.
- Write in batches (e.g. once a minute, one transaction) to spare SD cards and SSDs.
- Expose only "keep for N days" and a size cap; add custom date ranges in the charts, since Beszel and Uptime Kuma users ask for them.

### Gaps
- No measured database size for Beszel was found.

## 3. Which notification channels are simplest without a cloud account, and what does each need?

### Takeaway
ntfy, Gotify, Discord, Telegram and a generic webhook are each a single HTTP POST. One small HTTPS client covers them all; ntfy needs the least setup, and email is the only one needing a different protocol.

### Cited Findings

| Channel | Request | Credential | Limits |
|---|---|---|---|
| ntfy | POST or PUT text to `https://server/<topic>`; headers `Title`, `Priority` (1-5), `Tags`, `Click`, `Actions`; or JSON with `topic` to the server root — [docs](https://docs.ntfy.sh/publish/) | none for an open topic; topic name acts as the password | 4,096 bytes per message; 60-request burst, then 1 per 5 s; 250 messages/day on ntfy.sh — [limits](https://docs.ntfy.sh/publish/#limitations) |
| Gotify | POST `https://server/message`, fields `title`, `message`, `priority`, header `X-Gotify-Key` — [docs](https://gotify.net/docs/pushmsg) | app token, own server required | not checked |
| Discord | POST JSON `{"content": "..."}` to the webhook URL — [docs](https://docs.discord.com/developers/resources/webhook) | secret webhook URL | 2,000 characters |
| Telegram | HTTPS GET/POST `https://api.telegram.org/bot<token>/sendMessage`, `chat_id` and `text` — [docs](https://core.telegram.org/bots/api#sendmessage) | bot token + chat id | 1-4,096 characters |
| Apprise API | POST `/notify` with `urls` and `body` — [readme](https://github.com/caronc/apprise-api) | self-hosted service | not checked |

- Beszel and Scrutiny let users enter Shoutrrr-style URLs such as `discord://token@id`, `gotify://host/token`, `ntfy://user:pass@ntfy.sh/topic`, `telegram://token@telegram?chats=...`, `smtp://...`, `generic://example.com?template=json` — [Beszel](https://beszel.dev/guide/notifications/), [Scrutiny](https://github.com/AnalogJ/scrutiny/blob/master/example.scrutiny.yaml)
- Uptime Kuma claims 90+ services and names Telegram, Discord, Gotify, Slack, Pushover and SMTP first — [readme](https://github.com/louislam/uptime-kuma). It can also pass messages to Apprise — [wiki](https://github.com/louislam/uptime-kuma/wiki/Notification-Methods)

### Inferences
- "No cloud account" strictly holds for ntfy, self-hosted Gotify, webhooks to a local service, and Apprise. Discord and Telegram need an account with those services.
- Shoutrrr-style URLs are familiar and fit one line of config. Shoutrrr is a Go library, so a Rust program would implement the few schemes itself.
- Warn users that ntfy.sh topics without access control are readable by anyone who guesses the name; generate a long random topic and send no hostname by default.
- Needed around any channel: Test button, recovery message, repeat limit, retry when offline, duration in the text. A generic webhook with a body template reaches everything else.
- HTTPS sending requires adding a TLS client, which the tool may lack today.

### Gaps
- No usage ranking of channels was found. The order of preference is inferred from which channels tools list first.
- ntfy's authentication section (Basic, Bearer access tokens, query parameter) was seen only as headings; check before implementing.

## 4. How do Home Assistant MQTT discovery and Prometheus naming work for hardware sensors?

### Takeaway
One retained JSON message per machine creates all its sensors in Home Assistant. Prometheus expects base units in the metric name and labels for chip and sensor; node_exporter's `node_hwmon_*` is the model.

### Cited Findings
**MQTT discovery** — [MQTT integration](https://www.home-assistant.io/integrations/mqtt/)
- Topic: `homeassistant/<component>/[<node_id>/]<object_id>/config` (prefix configurable). For a whole device, use component `device` with one payload
- The device payload requires `device` and `origin`; entities go under `components`, each with `platform` and `unique_id`. Abbreviations exist (`dev`, `o`, `cmps`, `p`, `uniq_id`, `stat_t`, `dev_cla`, `unit_of_meas`, `val_tpl`, `avty_t`)
- Home Assistant publishes `online`/`offline` to `homeassistant/status`; devices should resend discovery on `online`, ideally after a random delay. Retained discovery also works but can leave ghost entities
- `availability_topic` defaults to payloads `online`/`offline`
- To remove an entity, publish an empty retained payload to its config topic; an empty device payload removes all its components

**Sensor fields** — [MQTT sensor](https://www.home-assistant.io/integrations/sensor.mqtt/)
- `expire_after`: seconds until the state becomes unavailable without updates (default never). The page advises against retaining state messages. With a `device_class`, the unit must be one allowed for that class. `suggested_display_precision` sets decimals; `entity_category` must be `diagnostic` when set
- `default_entity_id` sets the entity id; HASS.Agent had to replace the deprecated `object_id` option — [issue 361](https://github.com/hass-agent/HASS.Agent/issues/361)
- Device classes and units include `temperature` (°C, °F, K), `power` (W, kW...), `voltage` (V, mV...), `current` (A, mA...), `frequency` (Hz to GHz), `battery` (%), `data_rate`, `data_size`; state classes include `measurement` and `total_increasing`. There is no fan-speed class — [HA source](https://github.com/home-assistant/core/blob/dev/homeassistant/components/sensor/const.py)

**Prometheus**
- Prefix, one unit per metric, base units, plural unit suffix, `_total` for counters, `_info` for metadata. Celsius, volts, amperes, bytes, joules; percentages as a 0-1 `_ratio`; for power, prefer a joules counter. Avoid high-cardinality labels — [naming](https://prometheus.io/docs/practices/naming/)
- node_exporter hwmon: `node_hwmon_<type>_celsius`, `_volts`, `_amps`, `_watt`, `_rpm`, `_joule_total`, labels `chip` and `sensor`, with readable names in a separate `node_hwmon_sensor_label{chip,sensor,label}` metric — [source](https://github.com/prometheus/node_exporter/blob/master/collector/hwmon_linux.go)

### Inferences
Illustrative payload (my construction, untested), to `homeassistant/device/sysmon_<id>/config`:
```json
{"dev":{"ids":["sysmon_ab12"],"name":"Workstation"},
 "o":{"name":"system_monitor"},
 "avty_t":"sysmon/ab12/status",
 "stat_t":"sysmon/ab12/state",
 "cmps":{
  "cpu_temp":{"p":"sensor","uniq_id":"sysmon_ab12_cpu_temp","name":"CPU temperature",
   "dev_cla":"temperature","unit_of_meas":"°C","stat_cla":"measurement",
   "val_tpl":"{{ value_json.cpu_temp }}","exp_aft":120}}}
```
- Set an MQTT last-will of `offline` (retained) on the status topic, so a crashed PC shows as unavailable.
- Fan RPM: omit `device_class`, use unit `RPM` with `state_class` measurement.
- `unique_id` must be stable across reboots and driver order, or duplicate entities appear.
- Publish a chosen subset by default, not every sensor, at 10-60 s intervals.
- node_exporter's own `_amps`/`_watt`/`_joule_total` differ from the current guide's `amperes`/`joules`. Follow the guide for new metrics and avoid renaming existing ones without notice.

### Gaps
- The `state_class` abbreviation (`stat_cla`) and inheritance of `stat_t`/`avty_t` from the payload root were not confirmed in what I read; test against a broker.

## 5. How do they start at boot on each OS, and secure remote access?

### Takeaway
Each OS has its own mechanism: systemd, a Windows service, `brew services`. For security the robust patterns are agent-initiated connections, pinned keys or certificates, and warnings about default credentials; plain HTTP with a token is weaker than what current multi-machine tools ship.

### Cited Findings
**Start-up**
- Beszel, Linux: script creates a dedicated `beszel` user and a service, and the agent does not run as root; the sample systemd unit uses `NoNewPrivileges`, `ProtectSystem=strict`, `ProtectHome=read-only`, `Restart=on-failure`. macOS: Homebrew with `brew services`. Windows: WinGet or Scoop plus NSSM to create the service, with an optional firewall rule — [agent installation](https://beszel.dev/guide/agent-installation)
- windows_exporter: an MSI installs a Windows service, running as `LocalSystem` unless `SERVICE_ACCOUNT` is set, with an optional firewall exception (`ADDLOCAL=FirewallException`) — [readme](https://github.com/prometheus-community/windows_exporter)
- Go Hass Agent: desktop autostart entry on a desktop; systemd user service with lingering on a server — [readme](https://github.com/joshuar/go-hass-agent)

**Remote access**
- Beszel, SSH mode: the hub connects in; the agent accepts only the hub's ED25519 key and offers no shell. The hub does not verify the agent's host key, so the docs recommend WebSocket over HTTPS on untrusted networks. WebSocket mode: the agent connects out with a token, the hub proves itself by signing that token, and the agent's fingerprint locks the registration to the machine — [security](https://beszel.dev/guide/security)
- Beszel's secrets can come from files (`KEY_FILE`, `TOKEN_FILE`) — [env docs](https://beszel.dev/guide/environment-variables). Since 0.19.0 agents reject untrusted HTTPS certificates unless `CA_CERT_FILE` is set; 0.21.2 limits sign-in attempts to 10 per minute — [releases](https://github.com/henrygd/beszel/releases)
- Dozzle agents use TLS, but the bundled certificate is identical in every install, so its docs say it encrypts without authenticating; `generate-certs` makes a private pair — [agent docs](https://github.com/amir20/dozzle/blob/master/docs/guide/agent.md)
- Prometheus exporters share a `--web.config.file` format: certificate and key, client CA for mutual TLS, bcrypt-hashed basic-auth users — [exporter-toolkit](https://github.com/prometheus/exporter-toolkit/blob/master/docs/web-configuration.md)
- Glances: salted hash in the config, HTTP Basic or JWT; its docs warn that the password travels over clear HTTP to servers found on the network — [quickstart](https://github.com/nicolargo/glances/blob/develop/docs/quickstart.rst). In December 2026 it patched two relevant flaws: alert-action output redirection as root allowing file overwrite, and automatic discovery steering the poller to internal addresses — [v4.5.10](https://github.com/nicolargo/glances/releases/tag/v4.5.10)
- Survey: remote access is by VPN (2,902 of 4,081, 71%) and reverse proxy (2,716, 67%); 721 forward ports; 510 are LAN only — [survey data](https://github.com/selfhst/cdn/blob/main/assets/surveys/annual/2025-results.json)

### Inferences
- Suggested command: `system_monitor service install|uninstall|status`, writing a systemd unit (system or user), a launchd plist, or registering a Windows service. A Rust program can implement the Windows service interface itself, so NSSM is unnecessary.
- A service has no desktop session, so desktop notifications and tray functions stop working; phone/chat notifications become the main alert path. Offer "start at login" and "run as service" separately.
- Android needs its own foreground-service design; none of the tools' documentation read here covers it.
- TLS: accept a user certificate and key, or generate a per-install self-signed pair and pin its fingerprint when adding a machine. Never ship a shared certificate.
- Most users already have a VPN or reverse proxy, so documenting those and supporting a base path comes before building a full TLS stack. Keep the default bind on localhost.
- An optional push mode (agent connects out) helps laptops and machines behind NAT.
- The Glances flaws apply directly to features this tool has or may add: programs started by alerts must not go through a shell with sensor names in them, and polling should not follow redirects.

### Gaps
- launchd plists, Windows Task Scheduler and Android foreground services were not researched in primary documentation.
