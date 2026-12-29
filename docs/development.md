# Development

## Layout

| Path | Content |
| --- | --- |
| `src/providers/` | Sensor sources, one file each |
| `src/hub.rs` | Polls the sources, keeps statistics and history |
| `src/drivers/` | Driver scan per system |
| `src/disks/` | Folder scan, growth, deleting files, and the search for bad sectors |
| `src/inventory.rs`, `src/details.rs` | The hardware list, and the details of one device |
| `src/network.rs`, `src/security.rs` | Connections, and the live checks |
| `src/stress/` | Tests and the runner that queues, watches and saves them |
| `src/ai/` | Tools for language models, the MCP server, and the assistant |
| `skills/` | Recipes for models that use these tools |
| `.claude/skills/` | Recipes for working on this repository with an AI program |
| `src/export.rs` | File formats |
| `src/server.rs` | Dashboard server and API |
| `src/android.rs`, `android/` | Android app |
| `web/` | Dashboard, plain JavaScript without a build step |
| `tools/docs-media/` | Makes the pictures of this documentation |
| `packaging/` | Installer files, and the [desktop window](install.md#in-its-own-window) in `packaging/electron/` |

To add a sensor source, implement `Provider` and register it in `src/providers/mod.rs`. Keep sensor ids stable, because alerts and saved graphs refer to them. Wrap anything that may take longer than a few milliseconds in `Background`.

## Check your changes

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI checks with the Rust version set in `.github/workflows/ci.yml`. To move to a newer one, run `cargo clippy` with it, fix what it reports, and raise the version there.

The dashboard is compiled into the program, so rebuild after editing `web/`.

## Android

You need the Android SDK and NDK, JDK 17, Gradle and [cargo-ndk](https://github.com/bbqsrc/cargo-ndk).

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo ndk -t arm64-v8a -t x86_64 --platform 29 -o android/app/src/main/jniLibs build --release --lib
cd android && gradle assembleRelease
```

## Documentation

```sh
pip install -r docs/requirements.txt
mkdocs serve
```

- `docs/tutorial/` teaches step by step. `docs/theory/` explains how things work. The other pages are for looking things up.
- A lesson and its theory page link to each other. If you change one, check the other.
- Diagrams, pictures and clips are made by the scripts in [`tools/docs-media`](https://github.com/xsession/system_monitor/tree/main/tools/docs-media). Remake them when the pages they show change.
- Pictures show real hardware. Before you add one, check it for names, folders, programs and serial numbers.
