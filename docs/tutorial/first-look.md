# 1. First look

## Install and start

1. [Install System Monitor](../install.md) for your system.
2. Start **System Monitor** from the menu, or run this in a terminal:

    ```sh
    system-monitor
    ```

Your browser opens `http://127.0.0.1:8642`. That address means "this PC", so nobody else can open it.

## Read the Overview

[![The Overview page: tiles with small graphs on top, tables below](../assets/tutorial/overview.png)](../assets/tutorial/overview.png)

- **The tiles** show the value now, with its recent course below it.
- **CPU threads** has one bar for each logical CPU. The number at the right is its clock in MHz.
- **Programs** lists what is busiest. Start here when the fan gets loud. For Python, Docker and similar, it [shows what runs inside](../sensors.md#programs).
- **Temperatures** puts the hottest part first. A value turns orange or red as it nears its limit.
- **The status line** at the bottom says whether the dashboard is connected and whether an alert is up.

On the left are the other pages: Sensors, Graphs, Memory, Tests, Drivers, Network, Disks, Health, Alerts and Hardware. Point at an icon to see its name.

## Make it yours

![Dragging the side bar until the names appear, opening a menu with a right click, and a double click that resets the bar](../assets/tutorial/arrange.gif)

- Press the first symbol of the left bar to see the **names** of the pages, and again for the symbols only.
- **Drag** any line between two panels, up and down or sideways, to give one of them more room. The sizes are kept.
- **Double-click** an edge to bring back the usual size.
- **Right-click** nearly anything to see what you can do with it: plot a sensor, end a program, copy a value.

## Try the buttons on top

1. Press **Reset min/max**. The lowest, highest and average values start again from now.
2. Start a program that works the PC, and watch the **Highest** column.
3. Press **Hold** to freeze the numbers while you read them. Press it again to go on.
4. Press **Theme** if you prefer a light page.

!!! question "Is a value missing?"
    On Windows, temperatures of the CPU and the board need [LibreHardwareMonitor](../sensors.md#windows). On Linux, CPU power and drive health need root. If a source could not be read, the Overview says why.

!!! info "What happens inside"
    Every second, all readings take the same way through the program. [How it works](../theory/index.md) follows one of them.

Next: [watch and record](watch.md).
