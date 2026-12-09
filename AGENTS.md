# AGENTS.md

Antheia-MD 是用 Rust 编写的 Markdown 编辑器。光标所在块显示 Markdown 源文，其余内容排版显示，界面由 cpui 在 CPU 上绘制。Cargo manifest、公开 API 和 `scripts/check-boundaries.sh` 是 crate 职责与依赖关系的真源。

## 工作约定

- 源文是唯一事实，渲染、排版和光标位置都从源文推导。位置使用 UTF-8 字节偏移，只在输入法边界换成 UTF-16；内存中只保留 LF，读写时恢复文件原有编码与换行。
- 颜色取主题令牌，动效取 `antheia_theme::motion`。保留现有调用方契约，移除机制前先检查其调用者和测试。应用通过文件监视处理外部修改，保存调用 `antheia_io` 的原子写入。
- 源文件通常不超过 500 行。确需超过时，在首行写 `//! 超过 500 行：原因`；边界脚本会检查这一规则。
- 应用操作至少提供两个入口，浮层保持模态；HTML/PDF 导出完成后用外部阅读器核验 PDF。这些交互与视觉验收属于人工判断，不能由边界脚本代替。
- 编辑行为与设计文档描述产品承诺，测试是行为真源。修改规格时同步中英文版本，并为可观察行为补测试。

## 验证

按改动范围运行对应 crate 的测试。收尾时执行 `.github/workflows/ci.yml` 中的检查，以及 `scripts/check-boundaries.sh`、`scripts/check-spec.sh`。Windows 专用代码需要目标环境具备时再运行 `scripts/check-windows.sh`。

## 提交

提交信息使用 `scope: summary`，scope 为 crate 短名或 `docs`、`scripts`、`ci`、`vendor`。对用户可感知的重大改动，在 `CHANGELOG.md` 的“未发布”下补一行。
