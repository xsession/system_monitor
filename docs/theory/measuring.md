# Measuring

**Try it:** [First look](../tutorial/first-look.md) · **Look it up:** [Sensors](../sensors.md)

## One heartbeat

The hub reads all sources, processes the values, and sleeps for the rest of the interval. The interval is one second unless you [change it](../settings.md).

Some sources are slow. A drive may take seconds to report its health, and another PC may not answer at all. Each of these has its own thread, and the hub only takes over its latest result:

![The hub reads every second. A slow source takes 2.3 seconds on its own thread, and the hub uses its new result from the third second on.](../assets/theory/polling.svg)

| Source | Asked |
| --- | --- |
| Load, clocks, kernel sensors, NVIDIA | Every interval |
| Running programs | Every 3 seconds |
| Free space on drives | Every 10 seconds |
| Other PCs, LibreHardwareMonitor | Every interval, on their own threads |
| Windows hardware errors | Every minute |
| Drive health | Every 2 minutes, without waking a sleeping hard disk |

## Three kinds of values

**Read directly.** Temperatures, fan speeds and voltages. A chip measures them, and the system passes them on.

**Computed from a counter.** The hardware often only counts. The rate is the difference between two readings, divided by the time between them:

> rate = (counter now − counter before) ÷ time between

![The hardware counts up. The rate is the rise between two readings divided by the time between them.](../assets/theory/counter.svg)

CPU load comes from counted working time, network and drive speed from counted bytes, and Intel CPU power on Linux from counted energy. Such a value is the **average over the interval**. A spike of a tenth of a second is therefore flattened. The time between must be the real one: if a reading comes late, the rise is larger, but so is the time. The first reading after the start has nothing to compare with and is missing.

**Counted since the start.** Hardware errors and throttle events. The number itself says little; what matters is whether it grows.

## What happens to a reading

1. **Your correction** is applied: value × factor + offset.
2. **Calculated sensors** are worked out from the corrected values.
3. Values that are not numbers are dropped. A missing value stays missing and never becomes 0.
4. **Alerts** look at it.
5. The **history** takes it in.
6. The **live view** updates the lowest, highest and average value, and keeps the last hour.

If two sources report the same sensor, the first one counts.

## Names that stay

Every sensor has an id, such as `cpu/load`. Alerts, graphs and the history refer to it, so it must not change when you add a card or plug a drive into another port. That is why the id of an NVIDIA card contains its slot, and that of a drive's health a code computed from its model and serial number. The serial number itself is not shown.

## How exact is it?

- **Temperatures** usually come in whole degrees, and the chip's sensor may be off by a few. Compare values from the same sensor rather than from two different ones.
- **Clocks** change many times a second. You see a moment, or a short average.
- **Voltages** from board chips depend on the board's wiring, which not every board describes. If one is clearly wrong, [correct it](../sensors.md#your-own-names-and-sensors).
- **Power** is measured by some parts and estimated by others. The CPU's figure does not include the losses in the power supply.
- **Watching costs a little.** The monitor itself appears in the list of programs, so you can see how much.
