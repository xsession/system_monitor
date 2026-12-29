# Hardware

The Hardware page lists what the computer is made of: processor, memory, board, graphics, drives, monitors, PCI Express, USB, network and sound.

## Details of a device

Click a device to see everything the system knows about it in the bar on the right. Drag the edge of the bar to resize it.

- **Now**: its sensors with their current values.
- **Driver**: the result of the [driver scan](drivers.md), with what to do about a problem.
- Depending on the device: hardware id, connection and speed, power saving, partitions and where they are mounted, resolutions, caches, clocks and known weaknesses of the processor.

Most details come from Linux. Windows shows the properties it keeps for the device, and macOS only what is in the list.

!!! note
    The bar also shows serial numbers and network addresses. The list, **Save report** and the assistant leave them out, so those can be shared.

## What a part says about its condition

On Linux the bar also shows what each part counts itself. What needs attention stands at the top.

| Part | What it tells |
| --- | --- |
| Drive | Read and written in its whole life, hours, starts, worn-out sectors, temperature, its own verdict, all other counters; its partitions with what is in them; read and written since the PC started |
| Processor | How often and how long heat slowed it down, hardware errors |
| Memory | Corrected and other errors if it has error correction (ECC), programs that were ended because it was full |
| Graphics | Memory errors and retired pages if the card counts them, what holds it back now |
| PCI Express, network, USB | Errors on the link, damaged packets, overloaded ports |
| Battery | How much it still holds of what it held when new |

Below that are the warnings of the system's log that name the part, and from when on the log has them. A part that reports nothing says so.

Many drives tell their counters only to an administrator. **Read everything (password)** reads all drives at once and keeps the answer. Nothing is written to them. `system-monitor drives` prints the same.

## Right-click menu

| Entry | What it does |
| --- | --- |
| **Show details** | Opens the device in the bar |
| **Plot its sensors** | Shows them, and only them, on the Graphs page |
| **Show its driver** | Goes to its line on the Drivers page |
| **What takes the space on …** | Opens a mounted drive on the [Disks](disks.md) page and scans it if needed |
| **Search the web for it** | Opens a web search with its name and hardware id at duckduckgo.com |
| **Copy name**, **Copy hardware id**, **Copy all details** | Puts it on the clipboard |
| **Read the hardware again** | Finds what was plugged in or taken out |

A value in the bar can be copied with a right click too.
