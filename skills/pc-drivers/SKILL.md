---
name: pc-drivers
description: Find missing, failing or outdated drivers and explain the fix. Use for a device that does not work, or driver versions.
---

# Check the drivers

1. `drivers` without arguments: findings and devices with a problem, each with `what_to_do`.
2. For one device: `drivers` with `search`, such as wifi, nvidia or audio.
3. After the user changed something: `drivers` with `scan_again` = true.

## Report

- For each problem: the device, what is wrong, the command to fix it, and whether a restart is needed.
- If the device is not listed at all, the system does not see it. That points to the cable, the slot or a BIOS setting, not to the driver.
- The scan does not look for newer versions. For that, the user presses **Look for updates** on the Drivers page.
- Suggest only fixes that a tool gave, or that you are sure of. Do not make up package names.
