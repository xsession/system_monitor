# Assistant and MCP

Ask in your own words, and a language model looks at the PC for you: sensors, history, programs, drivers, health, network and tests. There are two ways to use it.

| You want to | Use |
| --- | --- |
| Ask inside the dashboard | The [assistant](#assistant): press **AI**, or **Alt+A** |
| Ask from Claude, LM Studio or another AI program | The [MCP server](#mcp-server) |

Both are off until you set them up.

## Assistant

![The assistant answers a question. One of its steps is open and shows what the tool returned.](assets/tutorial/assistant.png){ width="380" }

*Example answers.*

1. Press **AI** at the top right.
2. Choose where the model comes from, as described below.
3. Press **Save and test**. It checks that the model answers and can use tools.
4. Press **Model** to go back to the chat, and ask.

The chat shows each step the model takes. Click a step to see exactly what the tool returned. **Stop** ends an answer, **New** forgets the chat.

The model can look at everything, but it asks before it starts a test or changes an alert. It cannot run commands, close programs or read your files.

!!! note
    Models make mistakes. Check a value in the opened step before you act on it, above all before you delete or replace something.

### A model on this PC

Nothing leaves the PC, and it costs nothing. The model needs several GB of memory, and it loads the PC while it answers.

- **Ollama:** install it, then get a model that can use tools, such as `ollama pull qwen3:8b`.
- **LM Studio:** load a model and start its server on the Developer page. Set the context length there too.
- **llama.cpp, vLLM and others** that speak the OpenAI protocol: choose the same entry as for LM Studio, and enter the address.

**Find models on this PC** looks for these at their usual ports. **Context** is how much text the model can hold. Less than 12,000 tokens is too little for longer tasks. The address must begin with `http://`.

### Claude

Claude answers better and does not load the PC, but [what it sees leaves the PC](#what-leaves-the-pc), and your API account pays for each question. You need a [Claude Console](https://platform.claude.com/) account. Then do one of these:

- Sign in with `ant auth login`, using [Anthropic's command line tool](https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart). Do this as the user who runs the monitor.
- Or enter an API key in the settings.

The default model is Claude Opus 5.6, which needs an account with 30-day data retention. If a model declines a question, Anthropic lets another one answer, and the chat says so.

Claude is not available in the Android app. Local models are.

## MCP server

[MCP](https://modelcontextprotocol.io/) is how AI programs use tools of other programs. The server is part of System Monitor. If the dashboard is running, it uses its data and history. Otherwise it reads the sensors itself.

| Program | Set it up |
| --- | --- |
| Claude Code | `system-monitor mcp --install claude-code` adds the skills and prints the command that adds the server |
| LM Studio | `system-monitor mcp --install lmstudio` |
| Hermes Agent | `system-monitor mcp --install hermes` adds the server and the skills |
| Others | `system-monitor mcp --print json` prints the entry for their settings file |

The installer keeps everything else in the program's settings, and leaves a copy of the old file beside it. `--folder` sets a settings folder in another place. Restart the program afterwards.

Add `"--read-only"` after `"mcp"` in the entry to leave out all tools that start a test or change an alert. Without it, these tools are marked, and it is up to your AI program to ask you first.

If your dashboard uses another port or a token, add `"--url", "http://127.0.0.1:9000"` to the entry, and the variable `SYSTEM_MONITOR_TOKEN` to its environment.

### Another PC

The dashboard itself also answers MCP over HTTP at `/mcp`. It needs the same [header and token](api.md) as the API:

```sh
claude mcp add --transport http my-server http://192.168.1.20:8642/mcp \
  --header "X-System-Monitor: 1" --header "Authorization: Bearer <token>"
```

## Tools

| Tool | What it does |
| --- | --- |
| `overview` | The state of the PC now |
| `sensors`, `history` | Values now, and how they changed |
| `programs` | Busy programs, containers and scripts, now or earlier |
| `hardware`, `drivers`, `health` | What the PC is made of, and what is wrong with it |
| `disk_space` | How full the drives are, what takes the space, and which folders grow |
| `network`, `security` | Connections, open ports, and findings of the live checks |
| `alerts` | Rules, active alerts and events |
| `alert_add`, `alert_remove` | Change the rules. **Asks first** |
| `test_start` | Start a test of at most 10 minutes, with the usual temperature limits. **Asks first** |
| `test_status`, `test_stop`, `reports` | Follow or stop a test, and compare saved runs |
| `docs`, `skill` | Read this documentation, and the recipes below |

## Skills

A skill is a short recipe that tells a model how to go about a task. The assistant has them built in, and MCP clients get them as prompts.

| Skill | For |
| --- | --- |
| `pc-checkup` | A general check |
| `pc-is-slow` | Slowness and stutter |
| `pc-is-hot` | Heat, noise and throttling |
| `pc-crashes` | Restarts and freezes, and testing for faulty hardware |
| `pc-drivers` | Missing or failing drivers |
| `pc-security` | Findings, connections, open ports and VPN questions |
| `pc-benchmark` | Fair comparisons |
| `pc-alerts` | Setting up warnings |

They are plain text files in the [`skills` folder](https://github.com/xsession/system_monitor/tree/main/skills). To use them in a program that reads such files, copy the folders there.

## What leaves the PC

With a local model: nothing. With Claude, or a model server on another device, your questions and everything the tools return go there. That can be sensor values, names of hardware, programs, scripts and containers, names and sizes of folders and files if it looks at the disk space, and the addresses that programs are connected to. The same is true for the AI program that you connect over MCP: it sends this to the model that it uses.

Command lines, serial numbers and the contents of your files are not in it.

Your settings are in `ai.json` in the [data folder](settings.md#data-folder), keys included. On Linux and macOS only you can read this file. The dashboard never shows a saved key again. If you open the dashboard to the network, whoever has the token can also ask the model, at your cost.

## If it does not work

| You see | Do this |
| --- | --- |
| No model server answers | Start Ollama, or the server in LM Studio. Check the address |
| The model does not use tools | Choose a model made for tool use, for example a newer Qwen |
| It repeats itself or forgets the question | Raise the context, or press **New** |
| Claude needs a sign-in | Run `ant auth login`, or enter a key. A monitor that starts with the PC may not see a key from your terminal |
| The monitor needs its token | Set `SYSTEM_MONITOR_TOKEN` in the MCP entry |

How it works inside: [Assistant](theory/assistant.md).
