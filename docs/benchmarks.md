# Tests and benchmarks

*Learn it step by step: [tutorial](tutorial/test.md). How it works: [theory](theory/tests.md).*

Every test checks its own results. A run therefore gives two answers: whether the hardware computed correctly, and how fast it was.

!!! warning
    Tests load the hardware fully. Save your work first, above all on an overclocked or unreliable PC.

## One click

The panel **Benchmark and stress test** needs no settings:

- **Benchmark** measures one part with short runs of 15 seconds: the CPU with one thread and with all, the speed and delay of the RAM, and the arithmetic and memory of each GPU. The card shows the latest score and how it compares with your best one.
- **Stress test** loads one part fully for the chosen time and checks every result.
- **Benchmark all** and **Stress all at once** cover everything. The latter loads all parts at the same time, for the power supply and cooling.

They use the [temperature limits](#temperature-limits) from the form on the left, and their runs are saved with the others.

## The tests

| Test | What it does | Score |
| --- | --- | --- |
| CPU | Matrix arithmetic and hashing on every thread, compared bit by bit with a known answer | GFLOPS |
| Linpack | Solves a large system of equations and checks how exact the answer is | GFLOPS |
| Memory | Writes patterns to RAM, reads them back and inverts them | GB/s |
| GPU | Shader arithmetic, checked against the CPU and against itself | GPU GFLOPS |
| GPU memory | Writes patterns to graphics memory and verifies them | GPU GB/s |
| Drive | Writes a temporary file past the system's cache, reads it back and compares every byte | MB/s and operations per second |
| CPU + memory | Both at once | Both |
| CPU + GPU | Both at once, for the power supply and cooling | Both |
| Everything | CPU, memory, GPU and GPU memory at once | All |
| Cache and memory speed | Time per access, and reading speed of one core, for each cache level and for RAM | ns and GB/s |
| Monitoring, no load | Only records the sensors, for example at idle | None |

Scores are only comparable with other System Monitor scores.

A CPU error names the logical CPU that made it. The memory test covers the memory it can get, half of what is free by default. It cannot reach memory used by the system, so use a bootable tester for a complete check.

The drive test needs room for its file (1 GiB by default) and leaves another 1 GiB free. It writes the file again and again while it runs, which uses up a little of an SSD's life, so do not leave it on for days.

## Shape the load

- **Load.** *Steady* gives the most heat. *Sweeping* climbs from light to full load every 30 seconds, and *switching* jumps between idle and full load once a second. Both cause voltage swings that find instabilities a steady load misses.
- **Only on CPUs** limits the test to some logical CPUs.
- **Core by core** loads one core at a time and moves on after the given seconds. One core alone reaches its highest clock, so this finds cores that fail only when boosting. The score is the average per core.
- **All chosen at once** tests several GPUs together instead of one after another.

## Schedules

**Add to schedule** collects different runs in a list that is then done from top to bottom. Give the list a name to keep it. `system-monitor schedule <name>` runs it from the command line.

## Results

| Result | Meaning |
| --- | --- |
| Passed | Every result was correct |
| Errors found | A result was wrong, or the hardware [reported an error](sensors.md#hardware-errors). Undo overclocks and undervolts, then check cooling, memory settings and the power supply |
| Too hot | The temperature limit stopped the run |
| Stopped | You stopped it |
| Could not run | The message says why |

A short pass says little about stability. Test for at least an hour after changing voltages or clocks.

## Temperature limits

A run stops when a sensor stays at its limit for 3 seconds, or at once when it is 5 °C over. The defaults are 95 °C for the CPU and 88 °C for the GPU. Many laptops reach 95 °C under full load; compare with the limit shown on the Sensors page before you raise it.

If no temperature can be read, the run goes on and the result says that heat was not monitored.

## Compare settings

Enter several values to make one run for each combination. Threads `1, 6, 12` with SSE2 and AVX2 ticked makes six runs. A pause between runs lets the hardware cool down.

Finished runs are saved. Tick the ones to compare: the bars show their scores as a share of the best one, **Over time** lays their temperatures, power or clocks over each other, and the table shows the peaks and whether the hardware slowed itself down. **Export** saves the comparison in any of the [export formats](graphs.md#export-data). The web page has every run in detail with its charts.

For fair comparisons, close other programs, use the same duration, and run each setting more than once.

## From the command line

```sh
# One hour of CPU testing; the exit code is 0 only when it passes
system-monitor stress cpu --seconds 3600

# Compare thread counts and instruction sets
system-monitor bench cpu --threads 1,6,12 --simd base,avx2

# Compare two GPUs and save an Excel file
system-monitor bench gpu --gpu 0,1 --output gpus.xlsx --format xlsx

# Core by core, 10 seconds each
system-monitor stress cpu --cycle-seconds 10 --seconds 600

# Test a drive with a 4 GiB file
system-monitor stress storage --folder /mnt/data --memory-mb 4096

# Record the sensors while another program runs, and stop it when it gets too hot
system-monitor watch -- ./my-benchmark --fast
```

## Frame times

To see how smooth a game ran, record it with a program made for that and open the CSV file under **Frame times** on the Tests page. Open several files to compare them. From the command line: `system-monitor frames before.csv after.csv`.

=== "Linux"

    Install [MangoHud](https://github.com/flightlessmango/MangoHud) and start the game with:

    ```sh
    MANGOHUD_CONFIG=output_folder=$HOME,log_interval=0 mangohud ./game
    ```

    Left Shift + F2 starts and stops the recording.

=== "Windows"

    Get [PresentMon](https://github.com/GameTechDev/PresentMon/releases) and run it as administrator:

    ```sh
    PresentMon.exe --process_name game.exe --output_file game.csv
    ```

    Ctrl+C stops the recording.

| Figure | Meaning |
| --- | --- |
| Average FPS | Frames divided by time |
| 1 % low, 0.1 % low | Average speed of the slowest 1 % and 0.1 % of the frames. Low values feel like stutter |
| 99 % | 99 % of the frames were at least this fast |
| Stutters | Frames that took over 2.5 times as long as the 20 before them |

The files are not kept. Other programs may define the 1 % low differently, so only compare figures from the same program.
