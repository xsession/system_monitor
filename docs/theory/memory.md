# Memory

"How much memory does this program use?" has more than one right answer. This page explains which one the Memory page gives, how it knows since when, and what happens when you take memory back.

**Try it:** [Free up memory](../tutorial/memory.md) · **Look it up:** [Memory](../memory.md)

## Whose memory is it?

![Each program has memory of its own. Some is shared by several. The system and the file cache take the rest. Ending a program only gives back its own part.](../assets/theory/memory-parts.svg)

Programs share memory. Two windows of a browser use the same code, and the system keeps it only once. If each program were counted with everything it can see, shared parts would count several times, and the sum could be more than the PC has.

So a box shows only what **belongs to that program alone**. This has two advantages:

- The boxes add up. Nothing is counted twice.
- It is the amount you get back by ending the program.

Everything else has its own box. The one that surprises most is the **file cache**. The system uses spare memory to keep files it may need again, and gives it up at once when a program wants it. A PC with little *free* memory but a large cache is fine.

| Figure | Where Linux says it |
| --- | --- |
| A program's own part | `RssAnon` of the process |
| Shared, cache, system, free | `/proc/meminfo` |
| Other | What is left: drivers, graphics, and what nobody itemises |

Windows and macOS do not tell the parts apart in this way. There a program counts with all it uses, and the boxes are less exact.

For NVIDIA cards, the driver says how much each program holds. What it does not assign to a program appears as *Driver and system*.

## Since when?

No system records when memory was taken. The monitor works it out from what it sees every 3 seconds:

![The memory of a program over time. The mark "held since" moves on when the program takes much more, stays when it gives a little back, and starts afresh after most was given back.](../assets/theory/held-since.svg)

The rule is: **since when has the program held at least nine tenths of what it holds now, without a break?** That gives sensible answers in all cases:

- A program that takes a lot more counts from then on.
- Small ups and downs do not matter.
- Memory that was freed and taken again is new memory.

It does not need the whole course for this. It only keeps the moments at which the amount rose to a level that it has never dropped below since. That is a short list, even after weeks.

What a program already held when the monitor started may be much older. The page then says *before* that time instead of inventing one, and the map gives it a colour of its own.

## Letting go of a model

A language or image model can fill a graphics card for hours after its last use. Its server can let go of it without being ended:

![The monitor asks the model server what is loaded. When you press Unload, it tells the server to let go. The server frees the memory of the card and keeps running.](../assets/theory/unload.svg)

The monitor looks for programs named like Ollama or ComfyUI and asks them on this PC only, never on another one. The server does the work itself, so nothing breaks: it finishes what it is doing, and the next question loads the model again.

## Ending a program

This is the only place where System Monitor acts on another program, so much stands in the way of a mistake:

![Four questions are asked before a program is ended. Then it is asked to close, and only after three seconds may it be ended by force.](../assets/theory/end-program.svg)

**Still the same?** Systems use process numbers again. Between your look and your click, the program may have ended and another one got its number. So the time it was started must match as well.

**Not itself?** Ending the terminal in which the monitor runs would end the monitor, too. It therefore goes through everything that started it, one by one, and refuses to end any of it.

**Asked, not forced.** The first request is the same as at shutdown. A program can save, and may ask you something. Force skips all that, so you have to confirm it separately.

`end_programs = false` in the [settings](../settings.md) removes the ability altogether.

## Limits

- Small amounts are left out: programs under 8 MiB are added up in one box.
- Memory that was moved to the drive (swap) is not in the map. The list shows it.
- For cards from other makers it depends on the driver whether programs are named.
