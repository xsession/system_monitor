# 2. Watch and record

## Plot two temperatures

[![Searching for two sensors, ticking them, and pointing at their graph](../assets/tutorial/plot-sensors.gif)](../assets/tutorial/plot-sensors.gif)

1. Open **Sensors** and type `package` into the search box. It finds the temperature of the whole processor on Intel PCs. On an AMD PC, type `Tctl`.
2. Tick the box in front of it.
3. Search for `core temperature` and tick your graphics card.
4. Open **Graphs**. Both are in one chart, because both are temperatures.
5. Point at the chart to read the values at that moment.

The table below the chart sums up the window: smallest, largest, mean, and the swing between them.

## Look back in time

The monitor keeps its history on the disk. After it has run for a few hours, choose a longer **Window**:

[![Choosing 7 days, then clicking a peak to see which programs were busy](../assets/tutorial/history-click.gif)](../assets/tutorial/history-click.gif)

*Example data.*

- The line is the average. The band around it reaches from the lowest to the highest value.
- A gap means that the PC or the monitor was off.
- **Click a peak**, and **What was running** names the programs that were busy at that time.

That answers questions such as "why was the fan so loud at four?" even days later.

## Export the data

1. On **Graphs**, choose the window you want.
2. Next to **Export**, choose *plotted sensors* and *Excel (XLSX)*.
3. Press **Export data** and open the file.

For a picture of the chart, press **PNG** or **SVG** above it.

The same works without the dashboard. This records one minute to a file:

```sh
system-monitor record --seconds 60 --sensor cpu/load load.csv
```

!!! info "What happens inside"
    Why a peak never disappears when you zoom out, and how 90 days fit into a few megabytes: [History](../theory/history.md).

More: [Graphs and export](../graphs.md). Next: [find the busy program](busy-program.md).
