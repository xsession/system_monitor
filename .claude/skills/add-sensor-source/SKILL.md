---
name: add-sensor-source
description: Add or repair a source of sensor readings in System Monitor (a provider in src/providers). Use when asked to support a chip, device, tool or operating system interface.
---

# Add a sensor source

1. Read `src/providers/mod.rs` and one small provider, such as `src/providers/script.rs`.
2. Create `src/providers/<name>.rs` with a type that implements `Provider`. `poll` adds a `Reading` for each value.
3. Register it in `all` in `src/providers/mod.rs`, inside `config.enabled("<name>")`, so that users can turn it off. Limit it to its system with `#[cfg(...)]`.
4. Split reading from parsing. Test the parser with real output that you saved, also with broken and empty output.
5. Add the source to `docs/sensors.md`, and to the table in `docs/index.md` if it changes what works where.

## Rules

- Ids are stable and lower case, such as `gpu/0/temp`. Alerts, saved graphs and the history refer to them.
- Use base units: °C, V, A, W, RPM, MHz, bytes, percent. See `Kind` in `src/model.rs`.
- Give `limit` only if the hardware or its driver reports it. Do not guess one.
- A source that finds nothing stays silent. One that finds something it may not read says so in `notes`, with what to do.
- Leave out a value that cannot be read. Never put 0 in its place.
- Anything that can take more than a few milliseconds goes into `Background`.
- Only read. A provider never changes hardware.

## Check

Run the commands in `docs/development.md`. Then compare with another tool on real hardware: `cargo run -- sensors | grep <name>`.
