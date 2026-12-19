# Releasing

[中文](RELEASE.md) · English

This document covers how to publish a new version and how users upgrade.

## Before a release

1. In `CHANGELOG.md`, rename the "未发布" (Unreleased) section to the new version number and add a fresh, empty "未发布" above it.
2. Keep the version numbers in step: the workspace version in `Cargo.toml` and `MyAppVersion` in `scripts/installer/antheia.iss`. Never change the installer's `AppId`.
3. Check that the documents caught up with this version's changes, in both Chinese and English.
4. Run the full check:

   ```bash
   cargo test -p antheia-text -p antheia-md -p antheia-typeset -p antheia-engine -p antheia-io -p antheia-theme
   for seed in 1 7 42 77 99 1234 2026; do ANTHEIA_FUZZ_SEED=$seed ANTHEIA_FUZZ_ROUNDS=1500 cargo test -q -p antheia-engine random_keys; done
   bash scripts/check-boundaries.sh
   bash scripts/check-spec.sh
   bash scripts/check-windows.sh
   ```

5. Build the release on Windows and run the smoke test twice:

   ```powershell
   cargo build -p antheia-app --release
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Executable target/release/antheia-md.exe
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Executable target/release/antheia-md.exe -Blocks
   ```

6. Open documents in UTF-8, UTF-16 and GB18030, with LF and CRLF line endings; edit and save them, and confirm the encoding and line endings are unchanged.
7. If the main window hasn't changed much, regenerate the README screenshots with `bash scripts/readme-shot.sh` and compare them with the old ones to catch unintended changes.

## Packaging

When dependencies change, run `bash scripts/gen-notices.sh` first to update `THIRD-PARTY-NOTICES.html` (CI checks it). Compile `scripts/installer/antheia.iss` with Inno Setup. The installer puts it, `NOTICE` and `LICENSE` next to the exe. Upload the single-file `antheia-md.exe` and the installer to the GitHub Release for that version. GitHub exposes a SHA-256 digest for each asset. Paste this version's CHANGELOG entry into the description.

After changing the application icon, regenerate `antheia.res` with `llvm-rc antheia.rc` in `crates/antheia-app/windows/`.

On Linux x86_64, run the following commands to build all four packages. The CI checks package contents and launches all four builds.

```bash
bash scripts/linux/build-package.sh <output-directory>
bash scripts/linux/build-appimage.sh <output-directory>
bash scripts/linux/build-deb.sh <output-directory>
bash scripts/linux/build-rpm.sh <output-directory>
bash scripts/linux/smoke-package.sh <output-directory>/Antheia-MD-<version>-linux-x86_64.tar.gz
bash scripts/linux/smoke-appimage.sh <output-directory>/Antheia-MD-<version>-linux-x86_64.AppImage
```

Linux ARM64 (aarch64) uses the same tar.gz and deb build scripts on a native ARM64 host. CI uses `ubuntu-22.04-arm`, checks the glibc 2.35 baseline and launches the packaged app.

```bash
ANTHEIA_MAX_GLIBC=GLIBC_2.35 bash scripts/linux/build-package.sh <output-directory>
bash scripts/linux/build-deb.sh <output-directory>
bash scripts/linux/smoke-package.sh <output-directory>/Antheia-MD-<version>-linux-aarch64.tar.gz
bash scripts/linux/smoke-package-manager.sh <output-directory>/Antheia-MD-<version>-linux-aarch64.deb
```

On macOS, install Xcode Command Line Tools and run the following commands to build the app bundle, DMG and ZIP for Intel and Apple Silicon. The output directory's `logs` folder contains build and architecture check results.

```bash
rustup target add x86_64-apple-darwin aarch64-apple-darwin
bash scripts/macos/build-universal.sh /tmp/antheia-macos-output
```

The macOS bundle uses an ad-hoc signature and is unnotarized. Release notes should state where the app was run. Apple Silicon compilation and architecture checks still need hardware usage feedback.

Linux releases include an x86_64 glibc tar.gz, an AppImage, a Debian/Ubuntu `.deb`, and an `.rpm` for RPM systems with glibc 2.39 or newer. The tar.gz, AppImage and `.deb` require glibc 2.35 or newer. The `.rpm` requires glibc 2.39 or newer. AppImage supports `--appimage-extract-and-run` when FUSE is unavailable. Clipboard access works through X11, or XWayland in a Wayland session. The tar.gz runs from its extracted folder or can install a menu entry and Markdown open action for the current user without administrator access. GitHub Releases do not upload LICENSE, NOTICE or THIRD-PARTY-NOTICES.html as separate assets. The package contents retain these files, and the embedded materials remain available from the About page.

ARM64 release assets are named `Antheia-MD-<version>-linux-aarch64.tar.gz` and `Antheia-MD-<version>-linux-aarch64.deb`. The Debian package architecture is `arm64`, and both require glibc 2.35 or newer. Download these two application packages from the `Linux ARM64` workflow for a release.

## How users upgrade

Windows automatic silent updates are enabled by default. After startup, the app downloads a stable release in the background and verifies it against the SHA-256 digest provided by GitHub for the asset. A passive notice asks the user to restart when the update is ready. Installation runs silently after the app exits, and the next launch confirms the installed version. Settings can disable startup checks and automatic updates independently. The About page and command palette can also check manually and open the download page when automatic updates are disabled.

The installer installs per user, leaves the system's default-app settings alone, and does not delete settings or recovery data under `%APPDATA%\Antheia-MD`. Users of the single-file version close the program and replace the old `antheia-md.exe` with the new one.

Upgrading from the official 0.2.1 release or earlier to 0.3.0 requires one manual download and installation. Update macOS by downloading a new bundle. Its settings and recovery data live in `~/Library/Application Support/Antheia-MD`.
