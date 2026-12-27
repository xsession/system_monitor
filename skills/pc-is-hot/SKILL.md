---
name: pc-is-hot
description: Judge temperatures and find out why the PC is hot or loud. Use for heat, fan noise, throttling.
---

# Is it too hot?

1. `sensors` with `kind` = `temperature`. Compare `now` and `highest` with `limit`. The limit comes from the hardware and counts more than any rule of thumb.
2. `programs`: is it hot because it works, or while idle?
3. `health`: `slowdowns` says whether heat already costs speed.
4. `sensors` with `kind` = `fan`: does every fan turn? 0 RPM on a cool graphics card is normal.

| What you see | Meaning |
|---|---|
| More than 15 °C below the limit | Fine, also when it feels hot |
| Close to the limit under full load | Common in laptops. It costs speed, not data |
| Close to the limit with low load | Something is wrong: dust, dried paste, a fan that stands still |
| Memory or drive above 85 °C | Improve the air flow |

## Did it get worse?

`history` with the temperature and the load together, over `minutes` = 10080. The same load at a higher temperature than before points to dust or old paste.

## Report

Say the part, the temperature and its limit. Suggest the cheapest step first: close the program, free the vents, clean the fans, renew the paste.
