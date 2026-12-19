# 发布

中文 · [English](RELEASE.en.md)

这份文档讲怎样发布一个新版本，以及用户怎样升级。

## 发布前

1. 在 `CHANGELOG.md` 里，把「未发布」一节改成新版本号，再在上面留一个空的「未发布」。
2. 同步版本号：`Cargo.toml` 的工作区版本，和 `scripts/installer/antheia.iss` 的 `MyAppVersion`。安装程序的 `AppId` 不要改。
3. 检查文档是否跟上了这一版的变化，中英两份都要看。
4. 跑完整检查：

   ```bash
   cargo test -p antheia-text -p antheia-md -p antheia-typeset -p antheia-engine -p antheia-io -p antheia-theme
   for seed in 1 7 42 77 99 1234 2026; do ANTHEIA_FUZZ_SEED=$seed ANTHEIA_FUZZ_ROUNDS=1500 cargo test -q -p antheia-engine random_keys; done
   bash scripts/check-boundaries.sh
   bash scripts/check-spec.sh
   bash scripts/check-windows.sh
   ```

5. 在 Windows 上构建 release，跑两遍冒烟测试：

   ```powershell
   cargo build -p antheia-app --release
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Executable target/release/antheia-md.exe
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Executable target/release/antheia-md.exe -Blocks
   ```

6. 打开 UTF-8、UTF-16、GB18030 编码以及 LF、CRLF 换行的文档，编辑后保存，确认编码和换行保持原样。
7. 在 Linux x86_64 上运行下面的命令生成四种包。CI 会检查包内容和四种构建的启动。

   ```bash
   bash scripts/linux/build-package.sh <输出目录>
   bash scripts/linux/build-appimage.sh <输出目录>
   bash scripts/linux/build-deb.sh <输出目录>
   bash scripts/linux/build-rpm.sh <输出目录>
   bash scripts/linux/smoke-package.sh <输出目录>/Antheia-MD-<版本>-linux-x86_64.tar.gz
   bash scripts/linux/smoke-appimage.sh <输出目录>/Antheia-MD-<版本>-linux-x86_64.AppImage
   ```

   Linux ARM64（aarch64）使用同一份 tar.gz 和 deb 构建脚本，在原生 ARM64 环境运行。CI 使用 `ubuntu-22.04-arm`，检查 glibc 2.35 基线并运行包的启动检查。

   ```bash
   ANTHEIA_MAX_GLIBC=GLIBC_2.35 bash scripts/linux/build-package.sh <输出目录>
   bash scripts/linux/build-deb.sh <输出目录>
   bash scripts/linux/smoke-package.sh <输出目录>/Antheia-MD-<版本>-linux-aarch64.tar.gz
   bash scripts/linux/smoke-package-manager.sh <输出目录>/Antheia-MD-<版本>-linux-aarch64.deb
   ```

8. 主界面没有大改时，用 `bash scripts/readme-shot.sh` 重新生成 README 截图，和原来的对比，确认界面没有意外的变化。

## 打包

依赖有变化时先运行 `bash scripts/gen-notices.sh` 更新 `THIRD-PARTY-NOTICES.html`（CI 会核对）。用 Inno Setup 编译 `scripts/installer/antheia.iss`，安装包会把它与 `NOTICE`、`LICENSE` 放在 exe 旁边。把单文件版 `antheia-md.exe` 和安装包上传到对应版本的 GitHub Release，GitHub 会为每个资产提供 SHA-256 摘要，说明里贴上 CHANGELOG 中这一版的内容。

更换应用图标后，在 `crates/antheia-app/windows/` 下用 `llvm-rc antheia.rc` 重新生成 `antheia.res`。

macOS 上安装 Xcode Command Line Tools 后，运行以下命令生成包含 Intel 与 Apple Silicon 架构的应用包、DMG 和 ZIP。输出目录中的 `logs` 保存构建与架构检查结果。

```bash
rustup target add x86_64-apple-darwin aarch64-apple-darwin
bash scripts/macos/build-universal.sh /tmp/antheia-macos-output
```

macOS 包使用 ad-hoc 签名，尚未公证。发布说明应写明实际运行验证的平台，Apple Silicon 的编译与架构检查仍需实机使用反馈。

Linux 发布 x86_64 glibc 的 tar.gz、AppImage、Debian/Ubuntu `.deb` 和 glibc 2.39 及更新的 RPM 系统使用的 `.rpm`。这些资产共用同一个二进制，仍需要宿主系统的图形库和字体配置。tar.gz、AppImage 和 `.deb` 需要 glibc 2.35 或更高版本，RPM 需要 glibc 2.39 或更高版本。AppImage 可以用 `--appimage-extract-and-run` 绕过 FUSE。tar.gz 可直接运行，或执行 `install.sh` 添加当前用户的菜单入口和 Markdown 打开选项，不要求管理员权限。GitHub Release 不再单独上传 LICENSE、NOTICE 和 THIRD-PARTY-NOTICES.html，发行包内仍保留这些文件，程序内嵌的材料也可从「关于」页打开。

ARM64 发行附件使用 `Antheia-MD-<版本>-linux-aarch64.tar.gz` 和 `Antheia-MD-<版本>-linux-aarch64.deb`，Debian 包内的架构字段为 `arm64`，同样需要 glibc 2.35 或更高版本。发布时从 `Linux ARM64` 工作流下载这两个应用包。

## 用户怎样升级

Windows 自动静默更新默认开启，启动后在后台下载正式版，使用 GitHub 资产自带的 SHA-256 摘要校验。准备好后显示重启提示，应用退出后静默安装，下次启动提示更新成功。设置中可以分别关闭启动检查和自动更新。设置的「关于」页和命令面板都能手动检查，自动更新关闭时会打开下载页。

安装包按用户安装，不改系统的默认程序设置，也不删除 `%APPDATA%\Antheia-MD` 下的设置和恢复数据。单文件版的用户关闭程序后，用新的 `antheia-md.exe` 替换旧的即可。

从 0.2.1 及更早正式版升级到 0.3.0，需要手动下载安装一次。macOS 当前通过下载新包手动升级，设置和恢复数据保存在 `~/Library/Application Support/Antheia-MD`。
