# 11. Keep it running

History and alerts only work while the monitor runs. So let it start with the PC.

## Start with the PC

```sh
system-monitor autostart on
```

From the next sign-in on, it runs in the background. Open `http://127.0.0.1:8642` whenever you want to look. `system-monitor autostart off` undoes it.

For a server where nobody signs in, use the [system service](../install.md#start-with-the-pc). It runs as root, so its dashboard asks for a token. The same page says where to find it.

## Look from your phone

![The dashboard on a phone](../assets/tutorial/phone.png){ width="260" }

1. Stop the monitor if it runs.
2. Start it so that your network can reach it, with a secret of your own:

    ```sh
    system-monitor serve --address 0.0.0.0 --token "a-long-random-secret" --no-open
    ```

3. Find the PC's address, for example `192.168.1.20`, in its network settings.
4. On the phone, open `http://192.168.1.20:8642` and enter the token.

If the page does not open, the PC's firewall is probably blocking port 8642.

!!! warning
    The connection is not encrypted, and whoever has the token can start tests on this PC. Do this only in a network you trust.

This lasts until you stop it. The automatic start from above always stays private to this PC. To open the dashboard to your network every time, put the command from step 2 into a startup entry of your own.

## See several PCs in one place

One monitor can show the sensors of others. See [Other PCs](../sensors.md#other-pcs). To use the values in a smart home, set up [Home Assistant](../home-assistant.md).

## You are done

You can now watch, record, test and check a PC, and get told when something is wrong. From here:

- Look things up in the **Guide**.
- Read [How it works](../theory/index.md) to understand what the numbers mean and where their limits are.
