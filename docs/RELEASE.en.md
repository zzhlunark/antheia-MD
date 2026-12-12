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
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Blocks
   ```

6. Open documents in UTF-8, UTF-16 and GB18030, with LF and CRLF line endings; edit and save them, and confirm the encoding and line endings are unchanged.
7. If the main window hasn't changed much, regenerate the README screenshots with `bash scripts/readme-shot.sh` and compare them with the old ones to catch unintended changes.

## Packaging

When dependencies change, run `bash scripts/gen-notices.sh` first to update `THIRD-PARTY-NOTICES.html` (CI checks it). Compile `scripts/installer/antheia.iss` with Inno Setup. The installer puts it, `NOTICE` and `LICENSE` next to the exe. Upload the single-file `antheia-md.exe` and the installer to the GitHub Release for that version. GitHub exposes a SHA-256 digest for each asset. Paste this version's CHANGELOG entry into the description.

After changing the application icon, regenerate `antheia.res` with `llvm-rc antheia.rc` in `crates/antheia-app/windows/`.

## How users upgrade

Windows automatic silent updates are enabled by default. After startup, the app downloads a stable release in the background and verifies it against the SHA-256 digest provided by GitHub for the asset. A passive notice asks the user to restart when the update is ready. Installation runs silently after the app exits, and the next launch confirms the installed version. Settings can disable startup checks and automatic updates independently. The About page and command palette can also check manually and open the download page when automatic updates are disabled.

The installer installs per user, leaves the system's default-app settings alone, and does not delete settings or recovery data under `%APPDATA%\Antheia-MD`. Users of the single-file version close the program and replace the old `antheia-md.exe` with the new one.
