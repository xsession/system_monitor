# 3. Test the PC

A test loads the hardware and checks every result it computes. You learn two things: whether the PC makes mistakes, and how fast it is.

!!! warning
    Save your work first. A PC that is unstable may freeze or restart during a test.

## Your first run

[![Three CPU runs with 2, 4 and 8 threads, then their scores as bars](../assets/tutorial/run-test.gif)](../assets/tutorial/run-test.gif)

*Sped up. The three runs took about a minute.*

1. Open **Tests** and leave **Test** at *CPU*.
2. Set **Seconds per run** to `15`.
3. Enter `2, 4, 8` as **Threads**. Several values make one run each, so you can compare them.
4. Press **Run**.

While it runs, watch **Wrong results**. It must stay at 0. **Stop** at the top ends the test at any time.

## Read the result

[![Scores as bars, temperatures over time, and the list of runs](../assets/tutorial/compare.png)](../assets/tutorial/compare.png)

- **Result** should say *Passed*. *Errors found* means that the hardware computed something wrong. See [what to do](../benchmarks.md#results).
- **The bars** compare the scores. Here 8 threads are faster than 4, but not twice as fast.
- **Slowed down** gives the reason: this laptop throttled because of heat. Better cooling would make it faster.

If a run ends with *Too hot*, it reached the limit in the form. Read [Temperature limits](../benchmarks.md#temperature-limits) before you raise it.

## Compare a change

This is how you find out whether a change helped, for example new thermal paste or another power setting:

1. Run a test, with 60 seconds or more.
2. Make the change.
3. Run the same test again with the same settings.
4. Tick both runs under **Runs**, and choose *CPU temperature* next to **Over time**.

## Test for real

Fifteen seconds only show that the test works. To trust a PC, run these:

| Test | How long | Finds |
| --- | --- | --- |
| CPU, *steady* load | 1 hour | Too little cooling, too much overclock |
| CPU, *switching* load | 30 minutes | Voltage that sags when the load jumps |
| Memory | 1 hour | Bad or overclocked RAM |
| CPU + GPU | 30 minutes | A weak power supply |

Press **Add to schedule** instead of **Run** for each of them. Then **Run schedule** does them one after another, for example overnight.

More: [Tests and benchmarks](../benchmarks.md). How they find errors: [How the tests work](../theory/tests.md). Next: [find problems](problems.md).
