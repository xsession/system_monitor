# HTTP API

The dashboard uses this API, and your scripts can too. Bodies and answers are JSON. Errors have status 400 and an `error` text.

Requests other than GET need the header `X-System-Monitor: 1`, which keeps other websites from controlling the monitor through your browser. If a token is set, send `Authorization: Bearer <token>`.

| Request | Purpose |
| --- | --- |
| `GET /api/snapshot` | All sensors, busiest programs, active alerts, running test |
| `POST /api/history` | Past readings: `{"ids": [...], "seconds": 300}` |
| `POST /api/export` | The same as a file: add `"format"`. An empty `ids` means all sensors |
| `GET /api/info` | Hardware description |
| `GET /api/drivers` | Latest driver scan |
| `POST /api/drivers/scan` | Scan again |
| `GET /api/alerts`, `PUT /api/alerts` | Read events and rules; replace the rules |
| `POST /api/log/start`, `POST /api/log/stop` | CSV logging |
| `POST /api/stats/reset` | Reset lowest, highest and average |
| `GET /api/tests` | GPUs, thread count and instruction sets available for tests |
| `POST /api/tests/start` | Start runs: `{"runs": [{"test": "cpu", "seconds": 60}], "pause": 10}` |
| `POST /api/tests/stop` | Stop |
| `GET /api/reports` | Saved runs |
| `POST /api/reports/export` | Comparison as a file: `{"ids": [...], "format": "xlsx"}` |
| `DELETE /api/reports/<id>` | Delete a saved run |

Formats are `csv`, `tsv`, `json`, `jsonl`, `xlsx` and `md`.

A run accepts `test`, `seconds`, `threads`, `simd` (`auto`, `base`, `avx2`, `avx512`), `memory_mb`, `gpu`, `cpu_limit`, `gpu_limit`, `stop_on_error` and `label`.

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
