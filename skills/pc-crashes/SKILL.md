---
name: pc-crashes
description: Investigate restarts, freezes, blue screens, and test whether the hardware is stable. Use after a crash or for stability questions.
---

# Why did it crash?

1. `health`: `incidents` lists crashes, unexpected restarts, driver changes and drive errors with their time.
2. Ask the user what they did when it happened, if they did not say.
3. For a crash at a known time: `history` of the temperatures and the load around it. The record ends where the PC stopped.
4. `drivers`: a driver that changed shortly before is a suspect.

| What you see | Suspect |
|---|---|
| Hot until the record ends | Cooling |
| Restart without any message, under load | Power supply |
| Errors in memory, or crashes in different programs | Memory |
| Reports of the graphics driver | Graphics driver, then the card |
| Drive errors | Drive or cable. Save the data first |

## Test it

Only after the user agreed, because the PC gets hot and slow. Save open work first.

1. `test_start` with the part you suspect: `memory`, `cpu`, `gpu`, `vram`, or `power` for the power supply.
2. `test_status` with `wait_seconds` = 60, until `running` is null.
3. Any `wrong_results` above 0 means faulty or overclocked hardware. A short test without errors proves little: suggest a longer one on the Tests page.

## Report

Say what is proven, what is only likely, and the next step. Never name a part as broken without a wrong result or an error in the record.
