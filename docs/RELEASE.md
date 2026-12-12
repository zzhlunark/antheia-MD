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
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Blocks
   ```

6. 打开 UTF-8、UTF-16、GB18030 编码以及 LF、CRLF 换行的文档，编辑后保存，确认编码和换行保持原样。
7. 主界面没有大改时，用 `bash scripts/readme-shot.sh` 重新生成 README 截图，和原来的对比，确认界面没有意外的变化。

## 打包

依赖有变化时先运行 `bash scripts/gen-notices.sh` 更新 `THIRD-PARTY-NOTICES.html`（CI 会核对）。用 Inno Setup 编译 `scripts/installer/antheia.iss`，安装包会把它与 `NOTICE`、`LICENSE` 放在 exe 旁边。把单文件版 `antheia-md.exe` 和安装包上传到对应版本的 GitHub Release，GitHub 会为每个资产提供 SHA-256 摘要，说明里贴上 CHANGELOG 中这一版的内容。

更换应用图标后，在 `crates/antheia-app/windows/` 下用 `llvm-rc antheia.rc` 重新生成 `antheia.res`。

## 用户怎样升级

Windows 自动静默更新默认开启，启动后在后台下载正式版，使用 GitHub 资产自带的 SHA-256 摘要校验。准备好后显示重启提示，应用退出后静默安装，下次启动提示更新成功。设置中可以分别关闭启动检查和自动更新。设置的「关于」页和命令面板都能手动检查，自动更新关闭时会打开下载页。

安装包按用户安装，不改系统的默认程序设置，也不删除 `%APPDATA%\Antheia-MD` 下的设置和恢复数据。单文件版的用户关闭程序后，用新的 `antheia-md.exe` 替换旧的即可。
