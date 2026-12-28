# How it works

This is the theory of operation: what happens between a sensor on the board and a number on the page, and why it was built this way. You do not need it to use the program. It helps you judge how far to trust a value or a test. To learn the program by using it, take the [tutorial](../tutorial/index.md). Each page here names the lesson that goes with it.

## The whole picture

![Sources feed one polling thread. It corrects the values, checks alerts, writes the history and updates the live view. From there they reach the web server, the disk and messages.](../assets/theory/architecture.svg)

System Monitor is one program with one heartbeat. Once a second a single thread, the **hub**, collects all readings and passes them through the same stages in the same order. Everything else takes its data from there. So the dashboard, the alerts and the history never disagree about a value.

## One reading on its way

![Read, correct, calculate, check, record, show. From there it reaches messages, the disk and the browser.](../assets/theory/reading.svg)

Take the temperature of the processor. This is what happens to it within one second:

1. **Read.** The kernel gives `71000`, thousandths of a degree. The monitor turns that into 71.0 °C.
2. **Correct.** If you set a factor or an offset for this sensor, it is applied now.
3. **Calculate.** Sensors that you made from others, such as "hottest of all", get their new value.
4. **Check.** The rule "above 95 °C for 10 seconds" looks at it. 71 is fine, so its timer stays at zero.
5. **Record.** The value joins those of the same minute. When the minute is over, its lowest, average and highest value go to the disk.
6. **Show.** The highest value since the start is still 88, so only *Now* changes. Your browser asks for the live view every second and draws it.

If the rule had been broken for ten seconds, the banner would appear in the same round, and the message to your phone would be on its way. No part has to wait for another, and none can see a different value.

## Pages

| Page | Explains | Lesson |
| --- | --- | --- |
| [Measuring](measuring.md) | Where values come from and how exact they are | [1](../tutorial/first-look.md) |
| [History](history.md) | How months of data fit into a few megabytes | [2](../tutorial/watch.md) |
| [Programs over time](programs.md) | How the monitor knows which program it was | [3](../tutorial/busy-program.md) |
| [Memory](memory.md) | Whose memory it is, since when, and what ending a program does | [4](../tutorial/memory.md) |
| [Tests](tests.md) | How a program can notice that the hardware computes wrongly | [5](../tutorial/test.md) |
| [Health and drivers](diagnosis.md) | How findings are reached, and what they cannot know | [6](../tutorial/problems.md) |
| [Disks](disks.md) | How folders are added up and compared, and how bad sectors are found | [7](../tutorial/disks.md) |
| [Alerts](alerts.md) | Why an alert does not flicker, and how messages survive an outage | [8](../tutorial/alerts.md) |
| [Network and security](network.md) | How connections are matched to programs and VPNs, and how break-ins show | [9](../tutorial/network.md) |
| [Assistant](assistant.md) | How a language model looks at the PC, and what it cannot do | [10](../tutorial/assistant.md) |
| [Protecting the dashboard](security.md) | Who can reach the dashboard, and what stops the others | [11](../tutorial/keep-running.md) |

## Choices behind it

**A browser as the screen.** The same dashboard works on every system and on your phone. The program carries it inside, so there is nothing else to install.

**No cloud and no account.** Data stays in the [data folder](../settings.md#data-folder), and goes elsewhere only if you set that up.

**No kernel driver of its own.** Such drivers can read more, but a fault in one can crash the PC or open a security hole. System Monitor uses what the system and the makers' drivers offer. This is why Windows needs [LibreHardwareMonitor](../sensors.md#windows) for the board's sensors.

**Looking is separate from changing.** Scans and health checks only read. They suggest commands and never run them. The one exception is the memory page, which can [end a program](memory.md#ending-a-program), and only after you confirm.
