# 4. Free up memory

When memory runs short, the PC becomes slow or programs are ended without warning. You will see who holds it, and take some back.

<video controls muted playsinline preload="none" poster="../../assets/tutorial/memory.jpg" src="../../assets/tutorial/memory.mp4" aria-label="Looking at the memory map, unloading a model and ending a program"></video>

*Without sound. The programs are stand-ins, and their graphics memory is example data.*

## Read the map

Open **Memory**.

[![A map of the RAM and one for each graphics card. Each box is a program](../assets/tutorial/memory.png)](../assets/tutorial/memory.png)

1. The largest boxes are what matters. Point at one to see how much it holds and since when.
2. A box around several boxes is a program with several processes, such as a browser.
3. **File cache** is not lost. The system gives it up when a program needs the room.

So the PC is short of memory only if **Free** and **File cache** are *both* small.

## Find what was forgotten

Press **since when**. The colours now show the age:

[![The same map, coloured by the time since when the memory is held](../assets/tutorial/memory-since.png)](../assets/tutorial/memory-since.png)

Large and old is a good candidate: a program you opened in the morning, or a model that nobody has asked for hours.

Memory that was already taken when the monitor started has its own colour, because its age is not known. [Let the monitor start with the PC](keep-running.md) to avoid that.

## Unload a model

If you run Ollama or ComfyUI, its boxes are orange, and **Loaded models** lists what they hold.

1. Press **Unload…** and confirm.
2. The box on the graphics card disappears within seconds.

The program keeps running. It loads the model again when you next need it, which takes a moment.

## End a program

1. Right-click its box and choose **End…**, or use the button in the list.
2. Confirm. The program is asked to close, as at shutdown.
3. If it does not close within 3 seconds, you are asked whether to **end it by force**.

!!! warning
    Ended by force, a program cannot save anything. Try to close it in its own window first.

Buttons that are grey belong to programs of the system or of other users.

## Find a leak

A program that needs more and more memory without giving it back has a leak.

1. Right-click it and choose **Its use over time**.
2. Choose a **Window** of several hours.

A healthy program goes up and down. A leaking one only goes up, like a staircase.

!!! info "What happens inside"
    Why the boxes add up, how the monitor knows since when, and what is checked before a program is ended: [Memory](../theory/memory.md).

More: [Memory](../memory.md) in the guide. Next: [test the PC](test.md).
