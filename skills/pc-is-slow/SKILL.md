---
name: pc-is-slow
description: Find out why the PC, a program or a game is slow. Use for slowness, high processor or memory use, stutter.
---

# Why is it slow?

1. `programs`: what is busy now. Look `inside` groups: python and node show the script, containers show what runs in them.
2. `overview`: which part is at its limit?
3. `health`: `slowdowns` says whether heat or a power limit holds the PC back.

| What you see | Cause | What helps |
|---|---|---|
| One program uses most of the processor | That program | Close it, or limit it |
| One program uses about 100 / number of threads percent | It uses only one thread | More cores do not help |
| Memory above 90 % | Too little memory: the PC moves data to the drive | Close the largest program |
| A drive is above 90 % busy | Waiting for the drive | See `disk` in `programs` |
| Low load, but low clock and high temperature | Throttling | Read pc-is-hot |
| GPU above 95 % | The graphics card is the limit | Lower the graphics settings |

## Was it slow earlier?

- `history` with `sensors` = `["cpu/load", "memory/used-percent"]` and `minutes` for the time. It also names the programs that were busy at the peak.
- `programs` with `minutes_ago` for one moment.

## Report

Name the one program or part that limits, with its number. If nothing is at its limit, say so: then the program waits for something the monitor cannot see, such as a server.
