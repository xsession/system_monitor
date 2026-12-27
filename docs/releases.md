# Releases

Three GitHub workflows do the work:

| Workflow | Runs on | Does |
| --- | --- | --- |
| CI | Pushes to `main` and pull requests | Lints and tests on Windows, Linux and macOS; builds the Android app |
| Documentation | Pushes to `main` that touch the docs | Builds this site and publishes it to GitHub Pages |
| Release | Tags such as `v0.1.0` | Builds all installers and publishes a release |

## Publish a version

1. Set `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and commit both.
2. Tag the commit and push the tag:

    ```sh
    git tag v0.1.0
    git push origin v0.1.0
    ```

The workflow stops if the tag and `Cargo.toml` disagree. Start it by hand from the Actions tab to build the installers without publishing.

## One-time setup

**Documentation.** In the repository settings under **Pages**, set the source to **GitHub Actions**.

**Android signing.** Without a key, each release is signed with a throwaway key, and users must uninstall the old version before each update. Create a key once and keep a backup, because a lost key cannot be replaced:

```sh
keytool -genkeypair -keystore release.jks -alias system-monitor -keyalg RSA -keysize 4096 -validity 10000
base64 -w0 release.jks
```

Then add these repository secrets under **Secrets and variables > Actions**:

| Secret | Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | Output of the `base64` command |
| `ANDROID_KEYSTORE_PASSWORD` | Keystore password |
| `ANDROID_KEY_ALIAS` | `system-monitor` |
| `ANDROID_KEY_PASSWORD` | Key password |

**Windows and macOS.** The builds are not signed. Signing needs paid certificates from a certificate authority and from Apple.
