# Tests and benchmarks

Every test checks its own results. A run therefore gives two answers: whether the hardware computed correctly, and how fast it was.

!!! warning
    Tests load the hardware fully. Save your work first, above all on an overclocked or unreliable PC.

## The tests

| Test | What it does | Score |
| --- | --- | --- |
| CPU | Matrix arithmetic and hashing on every thread, compared bit by bit with a known answer | GFLOPS |
| Memory | Writes patterns to RAM, reads them back and inverts them | GB/s |
| GPU | Shader arithmetic, checked against the CPU and against itself | GPU GFLOPS |
| GPU memory | Writes patterns to graphics memory and verifies them | GPU GB/s |
| CPU and GPU together | Both at once, for the power supply and cooling | Both |

Scores are only comparable with other System Monitor scores.

A CPU error names the logical CPU that made it. The memory test covers the memory it can get, half of what is free by default. It cannot reach memory used by the system, so use a bootable tester for a complete check.

## Results

| Result | Meaning |
| --- | --- |
| Passed | Every result was correct |
| Errors found | The hardware made a mistake. Undo overclocks and undervolts, then check cooling, memory settings and the power supply |
| Too hot | The temperature limit stopped the run |
| Stopped | You stopped it |
| Could not run | The message says why |

A short pass says little about stability. Test for at least an hour after changing voltages or clocks.

## Temperature limits

A run stops when a sensor stays at its limit for 3 seconds, or at once when it is 5 °C over. The defaults are 95 °C for the CPU and 88 °C for the GPU. Many laptops reach 95 °C under full load; compare with the limit shown on the Sensors page before you raise it.

If no temperature can be read, the run goes on and the result says that heat was not monitored.

## Compare settings

Enter several values to make one run for each combination. Threads `1, 6, 12` with SSE2 and AVX2 ticked makes six runs. A pause between runs lets the hardware cool down.

Finished runs are saved. Tick the ones to compare: the chart shows their scores, and the table their peak temperatures, power and whether the hardware slowed itself down. **Export selected** saves the comparison in any of the [export formats](graphs.md#export-data).

For fair comparisons, close other programs, use the same duration, and run each setting more than once.

## From the command line

```sh
# One hour of CPU testing; the exit code is 0 only when it passes
system-monitor stress cpu --seconds 3600

# Compare thread counts and instruction sets
system-monitor bench cpu --threads 1,6,12 --simd base,avx2

# Compare two GPUs and save an Excel file
system-monitor bench gpu --gpu 0,1 --output gpus.xlsx --format xlsx
```
