# Health and drivers

Both pages work like a careful technician. They collect facts from places you could look at yourself, apply fixed rules, and say what they saw. Nothing is learned or guessed, and the same facts always give the same finding.

**Try it:** [Find problems](../tutorial/problems.md) · **Look it up:** [Health](../health.md)

## Drives

Drives count their own errors (SMART). Most of these numbers mean something different for every maker, so only the few that say something reliable are used:

| Fact | Judged as |
| --- | --- |
| The drive itself predicts its failure | Replace it |
| Sectors it cannot read | Replace it |
| Any error count that **grew** in the recorded history | Replace it |
| Replaced sectors, count unchanged | Watch it |
| Growing transfer errors | Probably the cable |
| 90 % of the write endurance used | Plan a replacement |

Growth matters more than the number. Ten bad sectors that have been there for years are less worrying than two new ones this week.

## Slowdowns

Processors and graphics cards lower their clocks when they get too hot or draw too much power, and they set a flag when they do. The monitor counts how often the flag was set in the last hour.

A flag alone is not a problem. So nothing is reported if a graphics card was hardly in use, if there were too few readings, or if the clock stayed within 3 % of its best anyway.

## Restarts without a shutdown

Before a normal shutdown, the system makes a note. If a start has no such note before it, the PC lost power, froze or crashed:

![Two starts follow each other without a shutdown between them. The monitor adds the last readings, an unfinished test, and drivers changed in the three days before.](../assets/theory/restart.svg)

The system can seldom say why. The monitor can add what it wrote down shortly before: the last temperatures and programs, whether a test was running, and which drivers had changed. These are **clues, not proof**. A driver that changed the day before may have nothing to do with it.

## Sleep

While the PC sleeps, the monitor stops as well. It notices afterwards that much more time has passed than it was awake for. The battery level before and after gives the loss per hour.

## The driver scan

On Windows, the Device Manager keeps a code for each device that does not work. The scan reads these codes and explains them.

Linux has no such list, so the scan works it out for each device:

![Is a driver attached? Does this kind work without one? Does the kernel have a module for it? The answers lead to OK, failed or no driver.](../assets/theory/driver.svg)

Every device tells who made it and what it is. The kernel has a table of which module fits which device. If the table knows a module but none is attached, the driver **failed**. If the table knows none, it is **missing**.

An attached driver can still have trouble. So the scan also reads the kernel's log for known messages, such as missing firmware. It then compares versions: an NVIDIA driver that was updated but not restarted no longer matches its other half, which is a common reason for programs suddenly not finding the card.

*Limit:* the log only goes back a while, and not every driver reports its problems.
