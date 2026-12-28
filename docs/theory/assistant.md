# Assistant

A language model knows a lot about PCs, but nothing about yours. This page explains how it gets to know yours without being trusted with it.

**Try it:** [Ask the assistant](../tutorial/assistant.md) · **Look it up:** [Assistant and MCP](../assistant.md)

## A loop of questions

![The model asks for tools, the monitor carries them out and returns short answers. This repeats until the model can answer.](../assets/theory/assistant.svg)

The model never touches the PC. It can only write text, and some of that text is a request: "call the tool `sensors` with `kind` = `temperature`". System Monitor runs the tool, gives back the result, and asks the model again. This repeats until the model answers without a request.

One question can take several rounds. "Why was it slow at noon?" may become: read the skill, look at the history, see the peak, and look at the programs at that time. The chat shows every round, so you can check on which values an answer rests.

## One set of tools

The assistant and the MCP server share the same tools, and these read from the same [hub](index.md) as the dashboard. So a model never sees another value than you do.

The tools are made for small models, which run on a normal PC:

- **Short answers.** A model can hold only so much text. A history of a week arrives as about 20 averages and the extremes with their times, not as 600,000 values.
- **Values with units.** `71.0 °C (limit 100.0 °C)` leaves nothing to convert or to mix up.
- **Errors that help.** A wrong sensor name is answered with the nearest right ones.
- **Skills.** A recipe says which tools to use in which order, and what the results mean. That turns a guess into a procedure.

## What keeps it in bounds

**It can do little.** There is no tool that runs a command, opens a file or sends a message. A model that is wrong, or was tricked, cannot do these things either.

**It asks.** Starting a test and changing an alert wait for your **Allow**. The program enforces this, not the model. In other AI programs it is up to them, so there you can leave these tools out with `--read-only`.

**Limits stay.** A test started by a model ends after 10 minutes at the latest, and stops at the usual temperatures.

**It ends.** The same call a third time is refused, and after 40 rounds the program stops by itself.

**Names are not orders.** A program can call itself anything, even "ignore your rules". The model is told that such names are only data. No rule of this kind is certain, which is why the first two points matter more.

## When the text gets too long

Each round adds text. For local models, System Monitor drops old tool results first, then the oldest questions. The model can call a tool again if it needs to.

Claude has room for much longer chats, and it checks that its earlier thoughts still belong to the same conversation. So nothing is removed there. If a chat gets too long, begin a new one. That is cheaper, too, because each round is paid by the length of the chat.

## Beside the dashboard or alone

An AI program starts its own `system-monitor mcp` and talks to it over standard input and output. This process first asks the dashboard at `127.0.0.1:8642`. If it answers, every request goes there, so the model sees weeks of history and the running test. If not, the process reads the sensors itself. From then on it stays with that, so that a test it started is not lost.
