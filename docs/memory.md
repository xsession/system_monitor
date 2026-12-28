# Memory

*Learn it step by step: [tutorial](tutorial/memory.md). How it works: [theory](theory/memory.md).*

The Memory page shows who holds the RAM and the memory of each graphics card, how much, and since when. It can also get the memory back.

## The maps

[![The Memory page with a map of the RAM and one for each graphics card](assets/tutorial/memory.png)](assets/tutorial/memory.png)

Each box is a program, as large as its share. Programs that run as several processes, such as browsers, get a box around their processes. The rest of the RAM has boxes too:

| Box | Meaning |
| --- | --- |
| Shared memory | Used by several programs together, and by files in memory |
| System | The system's own tables and buffers |
| File cache | Files kept to be faster. The system gives this up when a program needs it |
| Other | Drivers, graphics, and what the system does not itemise |
| Free | Not used by anything |

Point at a box to see its figures. Click it to find it in the list below, and right-click it for what can be done. **Colour** switches between what a box is and since when it is held. Memory that was already held when the monitor started has its own colour, because its true age is not known.

The RAM of a program is what only that program uses, so ending it gives that much back. The Programs table on the Overview counts shared parts as well and shows more. Shared memory, System and File cache are only told apart on Linux; elsewhere a program counts with all it uses.

The memory of graphics cards comes from the NVIDIA driver for each card. For other cards it depends on the driver.

## Since when

**Held since** is the time from which a program has held at least nine tenths of what it holds now. A program that gave memory back and took it again starts afresh. The monitor only knows what it saw: anything older is shown as *before* the time the monitor started. **Started** is when the program itself was started.

## Get memory back

**Unload** asks a model server to let go of its models. The program keeps running and loads them again when they are needed. This works with [Ollama](https://ollama.com) for each model, and with [ComfyUI](https://www.comfy.org) for all of its models at once. Both are found by themselves if they run on this PC.

**End** asks a program to close, as the system does at shutdown. If it has not closed after 3 seconds, you can end it by force; then it cannot save anything. Both ask first. On Windows, programs without a window can only be ended by force.

You can only end your own programs. System Monitor refuses to end itself or a program it was started from, and it checks that the process is still the one you saw.

To switch both off, set `end_programs = false` in the [settings](settings.md).

The use of memory over time, by program, is on the [Graphs page](graphs.md#programs).
