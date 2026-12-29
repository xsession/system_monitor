# Projects

A project is one file with all that a measurement depends on. Open it later, or on another PC, to measure in the same way.

It holds:

- the time between two readings
- which sensors go into the log, in which order
- corrections, names and calculated sensors
- the alert rules
- which sensors are plotted, and the time window
- the test runs of the queue, with their duration, load, threads, sizes and limits, and the pause between them
- the hardware, the system, the drivers and the version of System Monitor it was made with, only to compare

The name of the PC, serial numbers and passwords are not in it. Folders of storage tests are, with their full path.

## Make one

1. Tick the sensors to plot on the Sensors page, and set alerts and corrections as you need them.
2. Put the test runs into the queue on the [Tests](benchmarks.md) page. To record without any load, add a run of **Monitoring, no load**.
3. Press **Project** in the upper bar, then **Export…**.

A test that would choose its size by itself gets a fixed one. The memory test, for example, usually takes half of what is free, which is never the same twice.

## Measure again

Press **Project**, **Import…** and choose the file. Before anything changes, the page lists what is different: missing sensors, another processor, a new driver or kernel. A project made for other sensors still opens, and the columns of missing sensors stay empty.

**Measure…** then does all in one go: it starts the lowest and highest values afresh, writes a log, carries out all runs, and ends the log. The project is saved beside the log, so the numbers always come with how they were made. The reports of the runs are on the Tests page, ready to compare.

**Close project** brings back the interval, alert rules and corrections from before.

!!! note
    Room temperature, dust and other programs also change the results. Start with a cool PC and close what you do not need.

From the command line, without a dashboard and without touching your settings:

```sh
system-monitor project cooling.yaml --check   # only tell what is different
system-monitor project cooling.yaml           # measure
```

## The file

It is YAML, and can be changed in any text editor. A word that is not known is refused, with the reason, so a slip of the pen does not go unnoticed.

```yaml
format: system-monitor-project
version: 1
name: Cooling
notes: Lid open, 21 °C in the room
interval_ms: 1000
log:
  sensors:
    - cpu/load
    - hwmon/coretemp/temp1
tests:
  pause: 120
  runs:
    - test: monitor
      seconds: 300
    - test: cpu
      seconds: 600
      threads: 12
      cpu_limit: 95
```

What is left out has its usual value. Without alert rules in the file there are no alerts while the project is open. Anchors, tags, `>` and lists in brackets over several lines are not understood.
