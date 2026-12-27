---
name: add-security-check
description: Add or change a live security check in System Monitor (src/security.rs). Use when asked to detect a kind of malware, break-in or weak setting.
---

# Add a security check

1. Name the one trace it looks for, and the harmless things that leave the same trace. If those are common, do not add it.
2. In `src/security.rs`, write a function that takes what was seen and returns `Found` entries. Call it from `check` if it needs the live view, or from `hourly` if it reads files or starts a program.
3. Build the entry with `found`. The key must be the same for the same cause, or **This is expected** stops working.
4. Add it to `SERIOUS` only if a harmless cause is rare. Those raise an alert.
5. Test both sides: the trace is found, and each harmless cause is not.
6. Describe it in `docs/network.md`, with the systems it works on.

## Rules

- Only read. Never stop a program, block a connection or probe another machine.
- Say what was seen, not what it proves: "A program named xmrig is running", then what it can mean.
- `fixes` begin with the step that is safe for everyone. A command must be right for the system it is shown on.
- Never put a command line into a finding, because it can hold passwords.
- Send nothing to a server to look it up.
