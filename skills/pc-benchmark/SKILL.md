---
name: pc-benchmark
description: Run and compare benchmarks fairly. Use to measure speed, or to compare settings, cooling or earlier results.
---

# Measure and compare

1. `reports`: is there an earlier result to compare with?
2. `programs`: other busy programs spoil the result. Ask the user to close them.
3. `test_start` after the user agreed. Use the same `test`, `seconds` and `threads` as the result you compare with.
4. `test_status` with `wait_seconds` = 60, until `running` is null.
5. `reports` with the `ids` of both for a table.

## Which test

| Question | `test` |
|---|---|
| Processor | `cpu`, or `linpack` for a heavier load |
| Memory and caches | `latency` |
| Graphics card | `gpu` |
| Drive | `storage` |

## Read the result

- Less than 3 % difference is noise. Run it again before you call it faster.
- Look at `slowed_down_by` and `hottest`. A run that throttled measures the cooling, not the chip.
- Give the numbers with their units, and the difference in percent.
- For many settings at once, the Tests page can queue them.
