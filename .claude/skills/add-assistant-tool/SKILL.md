---
name: add-assistant-tool
description: Add or change a tool or a skill that language models get from System Monitor (src/ai/tools.rs, skills/). Use when the assistant or the MCP server should be able to do something new.
---

# Add a tool

1. Add an entry to `TOOLS` in `src/ai/tools.rs`, and its name to `Bench::call`. The assistant and the MCP server both take it from there.
2. Set `changes: true` if it changes a setting or loads the hardware. The user is then asked first.
3. Add a test with a wrong argument. The error must say what to do instead.
4. Add it to the table in `docs/assistant.md`.

A tool must not run a command that the model wrote, read a file of the user's, send data out, or show a command line of another program.

Answers are short, carry units, and give times as local dates. Small local models read them.

# Add a skill

1. Create `skills/<name>/SKILL.md`. The header has `name` and `description`; the description says when to use it.
2. Add it to `SKILLS` in `src/ai/tools.rs`, and to `docs/assistant.md`.
3. Put names of tools in backquotes. A test checks that they exist.

Keep it under 60 lines: steps, a table that leads from what is seen to what it means, and how to report.
