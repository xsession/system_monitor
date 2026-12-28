# Programs over time

"The fan was loud at four. What was it?" To answer that, the monitor has to know which program was busy at a time when nobody was looking.

**Try it:** [Find the busy program](../tutorial/busy-program.md) · **Look it up:** [Graphs](../graphs.md#programs)

## From processes to a chart

![Every three seconds all processes are read, added up by program, and the top ten of each measure are kept. The last hour stays in memory, longer times come from the history.](../assets/theory/programs.svg)

1. **Look.** Every 3 seconds the monitor reads all processes.
2. **Name.** `python` says little, so the [script is named](../sensors.md#programs) with it, and for a container the container.
3. **Add up.** A browser has dozens of processes. Those with the same name become one program.
4. **Keep the top.** For CPU, RAM, GPU and GPU memory, the ten biggest programs of each look are kept. The rest is too small to matter in a chart.

## How busy is a program?

The system counts the working time of every process. As with all [counters](measuring.md#three-kinds-of-values), the load is the rise between two looks, divided by the time between them:

> CPU of a program = working time used ÷ (time between looks × number of CPU threads)

So 100 % means *all* threads. A program that keeps one thread of twelve busy shows 8.3 %. That is why a PC can feel slow at 8 %: the one thread that counts is full.

The values of all programs add up to about the total load. The rest is the system itself, and programs that began and ended between two looks.

## Two memories

| | Last hour | Longer ago |
| --- | --- | --- |
| Step | 3 seconds | 1 minute for three days, then 15 minutes |
| Kept in | Memory, gone after a restart | [History](history.md) on the disk |
| Programs per step | The top 10 of each measure | The top 6 by CPU, 5 by RAM, 4 by GPU memory and 3 by GPU |

A step of the history holds averages. A program that was very busy for five seconds is a tall spike in the last hour, but only a small bump in last week's quarter of an hour.

## Reading the stack

The programs lie on top of each other, so the **upper edge is all of them together**. A program is as busy as its band is *thick*, not as high as it lies.

The eight programs that used most over the whole window get a colour. The others are added up. If you change the window, other programs may be among the eight.

Where the monitor was not running, the chart has a gap.

## Limits

- What begins and ends within 3 seconds may never be seen. Many short programs, as when compiling, show up in the total load but not here.
- Which program uses the GPU is only known for NVIDIA cards, from their driver.
