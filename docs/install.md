# Install

Installers are on the [releases page](https://github.com/xsession/system_monitor/releases). `SHA256SUMS` lists their checksums.

=== "Windows"

    Run `system-monitor-<version>-windows-x64-setup.exe`. It installs for your user account and needs no administrator rights.

    The installer is not signed, so SmartScreen may warn about it. Choose **More info**, then **Run anyway**, if the checksum matches.

    To see motherboard and CPU temperatures, also set up [LibreHardwareMonitor](sensors.md#windows).

=== "Linux"

    Debian, Ubuntu and relatives:

    ```sh
    sudo apt install ./system-monitor_<version>_amd64.deb
    ```

    Fedora, openSUSE and relatives:

    ```sh
    sudo dnf install ./system-monitor-<version>.x86_64.rpm
    ```

    Anywhere else, unpack the `.tar.gz` and run `./system-monitor`.

=== "macOS"

    Unpack the `.tar.gz` for your processor and run `./system-monitor`. The program is not notarized. If macOS blocks it, allow it in **System Settings > Privacy & Security**.

=== "Android"

    Open `system-monitor-<version>-android.apk` on the phone and allow your browser or file manager to install apps. Android 10 or newer is needed. See [Android app](android.md).

## First start

Start **System Monitor** from the menu, or run:

```sh
system-monitor
```

Your browser opens the dashboard. Close the terminal window, or press Ctrl+C in it, to stop. The [tutorial](tutorial/first-look.md) shows you around.

## Build it yourself

You need [Rust](https://rustup.rs) 1.94.1 or newer and a C compiler. Without the compiler, add `--no-default-features --features gpu-stress`, which leaves out [Claude](assistant.md#claude).

```sh
git clone https://github.com/xsession/system_monitor
cd system_monitor
cargo install --path .
```

To leave out both Claude and the GPU tests, which bring most of the dependencies, add `--no-default-features`.

## In its own window

From a copy of the source code, a starter script opens the dashboard as a desktop window instead of a browser tab. It uses [Electron](https://www.electronjs.org/).

=== "Windows"

    ```bat
    starter-electron.bat
    ```

=== "Linux and macOS"

    ```sh
    ./starter-electron.sh
    ```

You need [Node.js](https://nodejs.org) 22.12 or newer. The first start builds System Monitor and downloads Electron (about 120 MB), so it takes some minutes. `--check` does only this preparation.

- If a monitor is already running, the window shows that one, and it goes on when you close the window.
- Otherwise the script starts one, and closing the window stops it, together with a running test.
- Without Rust, the script uses an installed `system-monitor`. To use another one, set `SYSTEM_MONITOR_PROGRAM` to its path.

## Start with the PC

```sh
system-monitor autostart on
```

The monitor then starts in the background when you sign in, without opening the browser. It keeps recording the [history](graphs.md#history) and sending [alerts](alerts.md). It runs with your own rights, so readings that need an administrator stay hidden. `system-monitor autostart off` undoes it.

On a Linux server, where nobody signs in, create `/etc/systemd/system/system-monitor.service` instead. It runs as root and can read everything:

```ini
[Unit]
Description=System Monitor

[Service]
ExecStart=/usr/bin/system-monitor serve --no-open
Restart=on-failure
Environment=HOME=/root

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl enable --now system-monitor
```

Everybody who uses this PC can open `http://127.0.0.1:8642`, and the service has root's rights. So the dashboard asks for a token. The service makes one at its first start, and only root can read it:

```sh
sudo cat /root/.local/share/system-monitor/token
```

The browser remembers it until you close the tab. Programs that read the [API](api.md) or `/metrics` of this service need it too. To choose the token yourself, set `SYSTEM_MONITOR_TOKEN`, or write one of at least 8 characters into that file and restart the service.

This applies on Linux and macOS whenever System Monitor runs as root, also with `sudo system-monitor`. Older versions did not ask, so update if several people use the PC.

## Use it like an app

Open the dashboard in Chrome or Edge and choose **Install** in the address bar, or in Safari on a Mac **File > Add to Dock**. It then has its own window and icon. The monitor itself must be running.
