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

The workflow stops if the tag and `Cargo.toml` disagree. Before anything is published, it installs and starts the Windows installer, the `.deb` and the `.rpm`, starts the macOS build, and checks the signature of the APK. If one of them fails, there is no release.

A release contains:

| System | Files |
| --- | --- |
| Windows | `-windows-x64-setup.exe`, `-windows-x64-portable.zip` |
| Linux | `_amd64.deb`, `.x86_64.rpm`, `-linux-x64.tar.gz` |
| macOS | `-macos-apple-silicon.tar.gz`, `-macos-intel.tar.gz` |
| Android | `-android.apk` |
| All | `SHA256SUMS` |

To build the installers without publishing, open the **Actions** tab, choose **Release** and press **Run workflow**. The files are then attached to that run.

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
