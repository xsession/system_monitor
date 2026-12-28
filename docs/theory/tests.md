# Tests

A faulty PC does not always crash. It may also write down a wrong number and carry on. The tests are built to notice exactly that: every one of them **knows the right answer**, or can compute it a second way.

**Try it:** [Test the PC](../tutorial/test.md) · **Look it up:** [Tests and benchmarks](../benchmarks.md)

## CPU

At the start, a block of work is done: a chain of matrix multiplications that fits into the fastest caches, and rounds of a hash. This result becomes the reference, after five repeats have confirmed it. Then every thread does the same work again and again and compares its result **bit by bit**.

![One block of work gives a reference. Then every thread repeats the same work and compares each result bit by bit.](../assets/theory/test-loop.svg)

The same instructions on the same numbers must give the same bits. A single flipped bit anywhere changes the result, and the hash spreads it over all its bits.

Each thread stays on its own logical CPU, so an error tells you **which core** made it.

*Limit:* if the reference itself were wrong in the same way every time, nothing would be noticed. Faults of this kind are rare; unstable hardware errs at random.

**Linpack** takes another way. It solves a large system of equations and puts the answer back into them. What is left over must be tiny, and the same each time. It works through much more memory, so it also loads the path between CPU and RAM.

## Load that changes

Steady load makes the most heat. But some faults come from the **change**: when the load jumps, the current jumps with it, and the voltage dips for a moment until the regulators catch up.

![Steady load is always on. Sweeping load grows from short to long pulses. Switching load alternates evenly between on and off.](../assets/theory/load-shapes.gif)

All threads follow the same clock. If each switched at its own time, the jumps would even out.

## Memory

![A pattern is written, checked and inverted upwards, then checked and restored downwards, then checked once more](../assets/theory/moving-inversions.gif)

This method is called **moving inversions**. Every cell must hold a 0 and a 1, with its neighbours already changed or not yet changed, and in both directions. That finds cells that are stuck, that lose their value, or that change when a neighbour is written.

Six patterns take turns: all zeros, two alternating ones, a single 1 in every byte, the cell's own address, and random numbers. The address pattern finds wiring faults, where two addresses lead to the same cell.

*Limit:* a program only gets the memory that the system gives it. The rest is not tested. For that you need a tester that starts without a system.

## Graphics card

The card computes 262,144 small tasks at a time. The whole-number part is also computed by the CPU and must match exactly. The part with fractions is compared with the card's own first result, because cards may round differently from CPUs.

Work is sent in portions of about 50 milliseconds, two at a time. The card never idles, and the screen stays usable. If a portion takes longer than 20 seconds, the test reports that the card hangs.

The **graphics memory** test fills all blocks with patterns before it checks any of them. Checking at once might only read back from a cache.

## Drive

The test writes a temporary file and reads it back, **past the system's cache**. Otherwise you would test your RAM.

Every 4 KiB block contains data computed from its own position and from how often it has been written. So the test does not only find damaged data. It also finds a block that landed in the wrong place, and one the drive said it had written but had not.

## Cache and memory speed

![For the access time, every line names the next one in random order. For the speed, all lines are read in sequence.](../assets/theory/cache-latency.gif)

Processors guess what will be needed next and fetch it early. To measure the true **access time**, the test makes guessing impossible: each piece of memory says where the next one is, in random order. For the **reading speed**, everything is read in sequence, and guessing is welcome.

It repeats this with areas that fit into each cache level and one that fits into none. The best of many rounds counts, because other programs can only make it slower.

## Watching over the test

A separate thread watches the sensors. It stops the run when a temperature stays at its limit for 3 seconds, or at once when it is 5 °C over. It also notes the counts of hardware errors and what slowed the clocks down.

The verdict is reached in this order:

![Wrong results come first, then hardware faults, then a stop by heat or by you, then a test that could not run or verify nothing. Only what is left has passed.](../assets/theory/verdict.svg)

A wrong result counts even if you stopped the run a moment later. A run that could not check anything never passes.

Before a test starts, a note is written to the disk, and another after it ends. If the first has no second, the PC went down **during the test**, and the [Health page](../health.md) says so.

## Scores

The same runs also measure speed: the work done, divided by the time. A few things keep scores comparable:

- **Every round is the same work**, so a score only says how many rounds fit into a second.
- **One thread and all threads** are measured apart. One thread shows how fast a core can boost, all threads show what the cooling allows. If all threads of an 8-core processor only reach four times the score of one, heat or power is usually the limit, not the program.
- **The delay and the speed of the RAM** are different things. The delay hurts programs that jump around in memory, the speed those that go through a lot of it.

The one-click cards compare with your own best run, not with other PCs. A score that falls over months on the same PC says more than any table: often it is dust.

## What a pass means

A test can prove that a PC is unstable. It cannot prove that it is stable. A fault that shows once in five hours will probably not show in five minutes. So a longer test, and a mix of tests, makes a pass worth more.
