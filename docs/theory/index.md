# How it works

This is the theory of operation: what happens between a sensor on the board and a number on the page, and why it was built this way. You do not need it to use the program. It helps you judge how far to trust a value or a test. To learn the program by using it, take the [tutorial](../tutorial/index.md).

## The whole picture

![Sources feed one polling thread. It corrects the values, checks alerts, writes the history and updates the live view. From there they reach the web server, the disk and messages.](../assets/theory/architecture.svg)

System Monitor is one program with one heartbeat. Once a second a single thread, the **hub**, collects all readings and passes them through the same stages in the same order. Everything else takes its data from there. So the dashboard, the alerts and the history never disagree about a value.

| Page | Explains |
| --- | --- |
| [Measuring](measuring.md) | Where values come from and how exact they are |
| [History](history.md) | How months of data fit into a few megabytes |
| [Alerts](alerts.md) | Why an alert does not flicker, and how messages survive an outage |
| [Tests](tests.md) | How a program can notice that the hardware computes wrongly |
| [Health and drivers](diagnosis.md) | How findings are reached, and what they cannot know |
| [Network and security](network.md) | How connections are matched to programs and VPNs, and how break-ins show |
| [Assistant](assistant.md) | How a language model looks at the PC, and what it cannot do |
| [Protecting the dashboard](security.md) | Who can reach the dashboard, and what stops the others |

## Choices behind it

**A browser as the screen.** The same dashboard works on every system and on your phone. The program carries it inside, so there is nothing else to install.

**No cloud and no account.** Data stays in the [data folder](../settings.md#data-folder), and goes elsewhere only if you set that up.

**No kernel driver of its own.** Such drivers can read more, but a fault in one can crash the PC or open a security hole. System Monitor uses what the system and the makers' drivers offer. This is why Windows needs [LibreHardwareMonitor](../sensors.md#windows) for the board's sensors.

**Looking is separate from changing.** Scans and health checks only read. They suggest commands and never run them.
