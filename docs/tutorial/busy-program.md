# 3. Find the busy program

The fan is loud, or the PC feels slow. In a few minutes you know which program did it, even if it has finished.

<video controls muted playsinline preload="none" poster="../../assets/tutorial/busy-program.jpg" src="../../assets/tutorial/busy-program.mp4" aria-label="From a peak in the graph to the program that caused it"></video>

*Half a minute, without sound. The programs are stand-ins.*

## Right now

Open **Overview** and look at **Programs**. The busiest is on top. For most questions, this is enough.

100 % means all threads of the processor. On a PC with 12 threads, a program that shows 8 % keeps one of them completely busy.

## A few minutes ago

1. Open **Graphs** and tick **programs** above the charts.
2. Choose a **Window** that reaches back far enough.
3. Look for the hump and follow its colour to the list below.

[![CPU by program: one program makes the humps, the others stay flat](../assets/tutorial/programs-over-time.png)](../assets/tutorial/programs-over-time.png)

The list says when each program used **most**, and when it was **last busy**. A program is as busy as its band is thick; the upper edge is all of them together.

**RAM**, **GPU** and **GPU memory** at the top right show the same for those.

## One thread or all?

Tick **CPU threads**. Every line of the heat map is a thread, and brighter means busier:

[![A heat map with a line for each CPU thread](../assets/tutorial/threads-map.png)](../assets/tutorial/threads-map.png)

| You see | It means |
| --- | --- |
| One bright line, the others dark | A program that can only use one thread. A faster core helps, more cores do not |
| A bright spot that wanders from line to line | The same. The system moves the program around |
| All lines bright | The program uses the whole processor |
| All lines dark, but the PC is slow | The processor is not to blame. Look at the memory and the drives |

For exact values, choose **a chart each** instead of *heat map*.

## Last week

With a **Window** of 7 days, the chart comes from the history on the disk. It holds averages of up to 15 minutes and only the busiest programs, so short peaks look smaller.

!!! info "What happens inside"
    Every 3 seconds the monitor reads all processes, adds up those of the same program, and keeps the ten biggest. [Programs over time](../theory/programs.md) explains it.

More: [Graphs](../graphs.md). Next: [free up memory](memory.md).
