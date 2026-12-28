# HTTP API

The dashboard uses this API, and your scripts can too. Bodies and answers are JSON. Errors have status 400 and an `error` text.

Requests other than GET need the header `X-System-Monitor: 1`, which keeps other websites from controlling the monitor through your browser. If a token is set, send `Authorization: Bearer <token>`.

| Request | Purpose |
| --- | --- |
| `GET /api/snapshot` | All sensors, busiest programs, active alerts, running test |
| `POST /api/history` | Past readings: `{"ids": [...], "seconds": 300}`. Over an hour, `low` and `high` hold the extremes |
| `GET /api/programs?time=<ms>` | The busiest programs at a time, in milliseconds since 1970 |
| `GET /api/programs/usage?of=cpu&seconds=3600` | What the biggest programs used over time. `of` is `cpu`, `memory`, `gpu` or `gpu_memory` |
| `POST /api/programs/end` | End one of your programs: `{"pid": 123, "started": 1700000000, "force": false}`. `started` is in the snapshot and guards against a new process with the same number. `ended` is false if it is still there after 3 seconds |
| `GET /api/memory` | Who holds the RAM and the memory of each card, and since when; loaded models |
| `POST /api/memory/unload` | Unload a model from that list: `{"url": "...", "name": "..."}` |
| `GET /api/health` | Drives, slowdowns, services and the last 30 days |
| `GET /api/disks` | Drives with their growth, scans, and what is running |
| `POST /api/disks/scan`, `DELETE /api/disks/scan` | Scan a folder: `{"root": "/home"}`; stop |
| `GET /api/disks/folder?root=/home&at=me/video` | One folder of the last scan, and what grew in it. `since` picks the scan to compare with, by its time |
| `GET /api/disks/trend?root=/home&at=me` | Its size in all kept scans |
| `POST /api/disks/daily` | Scan every day: `{"root": "/home", "on": true}` |
| `GET /api/disks/drives` | Physical drives with their partitions and last check |
| `POST /api/disks/surface`, `DELETE /api/disks/surface` | Search for bad sectors: `{"drive": "/dev/sda", "quick": true}`; stop |
| `GET /api/network` | Networks, connections, open ports and findings of the live checks |
| `POST /api/network/expected` | Accept a finding: `{"key": "...", "expected": true}` |
| `POST /api/export` | The same as a file: add `"format"`. An empty `ids` means all sensors |
| `GET /api/info` | Hardware description |
| `GET /api/drivers` | Latest driver scan |
| `POST /api/drivers/scan` | Scan again |
| `GET /api/alerts`, `PUT /api/alerts` | Read events and rules; replace the rules |
| `POST /api/updates` | Look for driver and firmware updates. Can take minutes |
| `POST /api/frames` | Judge a frame time recording; the CSV file is the body |
| `POST /api/notify/test` | Send a test message to every phone and chat |
| `POST /api/log/start`, `POST /api/log/stop` | CSV logging |
| `POST /api/stats/reset` | Reset lowest, highest and average |
| `GET /api/tuning`, `PUT /api/tuning` | Sensor names, corrections, hidden and calculated sensors |
| `GET /api/report` | The whole PC as a web page |
| `GET /api/tests` | GPUs, drives, cores and instruction sets available for tests |
| `GET /api/schedules`, `PUT /api/schedules` | Saved schedules |
| `POST /api/tests/start` | Start runs: `{"runs": [{"test": "cpu", "seconds": 60}], "pause": 10}` |
| `POST /api/tests/stop` | Stop |
| `GET /api/ai` | The chat with the [assistant](assistant.md). `?known=<version>` answers briefly if nothing changed |
| `POST /api/ai/send`, `POST /api/ai/stop` | Ask: `{"text": "..."}`; stop the answer |
| `POST /api/ai/allow` | Answer a request to change something: `{"step": 3, "yes": true}` |
| `DELETE /api/ai` | Begin a new chat |
| `GET /api/ai/settings`, `PUT /api/ai/settings` | The model. Saved keys are never returned |
| `POST /api/ai/tool` | Run one [tool](assistant.md#tools): `{"name": "overview", "arguments": {}}` |
| `POST /mcp` | [MCP](assistant.md#another-pc) over HTTP |
| `GET /api/reports` | Saved runs, without their course over time |
| `GET /api/reports/<id>` | One run in full |
| `POST /api/reports/export` | Comparison as a file: `{"ids": [...], "format": "xlsx"}` |
| `DELETE /api/reports/<id>` | Delete a saved run |

Formats are `csv`, `tsv`, `json`, `jsonl`, `xlsx`, `md` and `html`.

A run accepts `test`, `seconds`, `threads`, `simd` (`auto`, `base`, `avx2`, `avx512`), `cores` (list), `cycle_seconds`, `load` (`steady`, `sweep`, `switch`), `memory_mb`, `vram_mb`, `gpus` (list), `folder`, `cpu_limit`, `gpu_limit`, `stop_on_error` and `label`.

```sh
curl -H "X-System-Monitor: 1" -H "Content-Type: application/json" \
  -d '{"ids": ["cpu/load"], "seconds": 60, "format": "csv"}' \
  http://127.0.0.1:8642/api/export
```

## Prometheus

`GET /metrics` serves every sensor in the Prometheus text format:

```yaml
scrape_configs:
  - job_name: system-monitor
    static_configs:
      - targets: ["127.0.0.1:8642"]
```
