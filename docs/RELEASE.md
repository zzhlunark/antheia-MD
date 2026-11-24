# Windows 发行与更新

单文件 `antheia-md.exe` 可直接运行；Inno Setup 安装包使用同一个可执行文件，另带文档图标和文件关联。安装包按用户安装，不写系统的 `UserChoice`，也不删除 `%APPDATA%\Antheia-MD` 下的设置和恢复快照。

## 原位更新

先关闭 Antheia-MD。备份安装目录中的旧 `antheia-md.exe`，再用验收通过的新版替换它；无需重装或移动用户数据。若 SmartScreen 出示警告，先核对文件来源和散列，再决定是否运行。

## 发布流程

1. 同步 `Cargo.toml` 的工作区版本和 `scripts/installer/antheia.iss` 的 `MyAppVersion`，保留安装程序的 `AppId`。
2. 按 [`AGENTS.md`](../AGENTS.md) 的顺序执行离线检查、测试、分层检查和 release 构建。将两套 Windows 冒烟脚本的 `-Executable` 指向 release 产物。
3. 复测 UTF-8、UTF-16、GB18030 与 LF/CRLF 文档的打开、编辑、再保存，确认编码和行尾保持。混合行尾按检测结果统一保存。
4. 用 Inno Setup 6 编译 `scripts/installer/antheia.iss`。将绿色版、安装包和 `SHA256SUMS` 上传到对应版本的 GitHub Release。

更换应用图标后，在 `crates/antheia-app/windows/` 下用 `llvm-rc antheia.rc` 更新 `antheia.res` 再构建。可执行文件使用该预生成资源。

应用能检查 GitHub Releases 并打开下载页，不会自动替换可执行文件。
