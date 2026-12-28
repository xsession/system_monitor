# Alerts

**Try it:** [Get told](../tutorial/alerts.md) · **Look it up:** [Alerts](../alerts.md)

## Waiting on both sides

A temperature that swings around 95 °C crosses the line many times a minute. Without care, each crossing would be a message. Every rule therefore has a time, and it counts in **both directions**:

![A short peak above 95 °C starts the timer but raises nothing. After ten seconds above, the alert is raised. It clears only after ten seconds below.](../assets/theory/alert-timing.gif)

- The value must stay over the limit for the whole time before the alert is raised. The first peak in the picture is too short.
- It must be fine for just as long before the alert clears. The short dip does not end it.
- Every change of side starts the timer again.

A rule can cover many sensors, such as "any GPU temperature". Each sensor then has its own timer and its own alert.

## Five conditions

| Condition | Meant for |
| --- | --- |
| Goes above, goes below | Temperatures, load, free space |
| Stops reporting | A device or a PC that vanished |
| Grows | Error counts. A drive with 8 old errors is no news; the ninth is |
| Stands still while hot | Fans |

**Grows** remembers the highest count so far, also across restarts. It is an event and has no end.

**Stands still while hot** knows that many fans stop on purpose when it is cool. It needs three things at once: the fan has turned before, it is at 0 now, and the processor or that graphics card is hot.

If a sensor with an open alert is gone for five minutes, the alert is dropped.

## Across a restart

Open alerts are written to the disk. After a restart the monitor knows what it has already told you, and does not say it again.

## Delivering messages

Each phone or chat service has its own queue. A dead service cannot hold up the others, and none of them can hold up the measuring. If a delivery fails, the monitor tries again after 5 seconds, then 15, 45 and so on up to every 5 minutes. After 6 hours it gives up, because by then the message would confuse more than help.

A PC that is off or frozen cannot send anything. To notice that, let a [second PC watch it](../sensors.md#other-pcs), or use [Home Assistant](../home-assistant.md).
