# History

One hundred sensors, read every second for 90 days, would be almost 800 million values. Nobody needs last month second by second, so the monitor keeps recent data fine and old data coarse.

**Try it:** [Watch and record](../tutorial/watch.md) · **Look it up:** [Graphs and export](../graphs.md)

## Three levels of detail

![A minute of readings is reduced to its lowest, average and highest value and stored as one row. Fifteen minutes become one coarser row.](../assets/theory/history-tiers.gif)

| Level | Kept in | Kept for |
| --- | --- | --- |
| Every reading | Memory | 1 hour |
| 1 row a minute | Disk | 3 days |
| 1 row per 15 minutes | Disk | 90 days, or as [set](../settings.md) |

A row holds three numbers for each sensor: the lowest, the average and the highest value. The average alone would hide what you look for most. A CPU that touched 100 °C for two seconds may average 60 °C in that quarter of an hour, but the highest value still says 100.

With each row go the busiest programs of that time. That is what you see when you click in a graph.

## Drawing it

A chart has room for about 1,500 points. If a range has more rows, neighbours are merged: the lowest of the lowest, the highest of the highest, and the mean of the averages. So **a peak never disappears** by zooming out. The band shows it, even where the line does not.

Where no rows exist, the line is broken. A straight line across a gap would claim something nobody measured.

## Files that survive a crash

A monitor is most interesting when the PC has just crashed, so its files must survive that.

![A record consists of length, type, checksum and content. In a day's file the last record is cut off.](../assets/theory/record.svg)

There is one file per day and level. New records are only ever added at the end, and old ones are never rewritten. If the power fails while one is being written, only that record is damaged. The next start notices it by its length and checksum, cuts it off and goes on.

Sensor names are stored once per file. After that, a sensor takes 14 bytes in a row: 2 for its number and 4 for each of the three values. Old files are deleted as a whole when their time is up.

A lock makes sure that only one monitor writes. A second one shows the history but adds nothing to it.
