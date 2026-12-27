# Graphs and export

## Plot sensors

Pick sensors from the list on the left, or tick them on the Sensors page. Sensors that measure the same thing share a chart, up to eight per chart. Different quantities get separate charts, so each has one honest axis.

Point at a chart, or select it and use the arrow keys, to read the exact values. The chart holds still meanwhile. **A lane each** gives every sensor its own chart. The table below the charts sums up the window shown.

The monitor remembers the last hour at one reading per second. Change [`history`](settings.md) to keep more. For recordings that must survive a restart, use logging or `system-monitor record`.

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
