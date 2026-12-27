# Graphs and export

## Plot sensors

Pick sensors from the list on the left, or tick them on the Sensors page. Sensors that measure the same thing share a chart, up to eight per chart. Different quantities get separate charts, so each has one honest axis.

Point at a chart, or select it and use the arrow keys, to read the exact values. The chart holds still meanwhile. **A lane each** gives every sensor its own chart. The table below the charts sums up the window shown.

Click in a chart to see which programs were busy at that time.

## History

The last hour is kept second by second. Longer ranges come from the disk and survive a restart:

| Range | Resolution |
| --- | --- |
| Up to 2 days | 1 minute |
| Up to 90 days | 15 minutes |

The line is the average, and the shaded band reaches from the lowest to the highest value. A gap means that the monitor was not running. Exports of more than an hour contain the averages.

With 120 sensors this takes about 3 MB a day for the last three days and 0.2 MB a day before that. [`history_days`](settings.md) sets how long it is kept; `0` keeps nothing. The history includes the names of the busiest programs, and never leaves this PC.

For every reading over a longer time, use logging or `system-monitor record`.

## Export data

Choose a time range, the plotted sensors or all sensors, and a format:

| Format | Good for |
| --- | --- |
| CSV | Spreadsheets and scripts |
| Excel (XLSX) | Excel and LibreOffice, with real dates and numbers |
| JSON | One document, an object per reading time |
| JSON Lines | Streaming into databases and log tools |
| TSV | Pasting into spreadsheets |
| Markdown | Reports, issues and chats |
| Web page (HTML) | Reading and printing |

Each row is one point in time. Column names include the unit. Data is always in bytes and bytes per second.

**PNG** and **SVG** on a chart save it with its title and legend.

## From the command line

Record for five minutes; the file extension picks the format:

```sh
system-monitor record --seconds 300 --sensor "hwmon/*" --sensor cpu/load run.xlsx
```

`system-monitor sensors --json` lists the sensor ids.
