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

Your browser opens the dashboard. Close the terminal window, or press Ctrl+C in it, to stop.

## Build it yourself

You need [Rust](https://rustup.rs) 1.89 or newer.

```sh
git clone https://github.com/xsession/system_monitor
cd system_monitor
cargo install --path .
```

To leave out the GPU tests, which bring most of the dependencies, add `--no-default-features`.
