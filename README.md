# Antheia-MD

Antheia-MD 是用 Rust 和 GPUI 编写的轻量 Markdown 编辑器。编辑视图直接显示排版结果，保存的是 Markdown 源码。Windows 是当前的验收平台。

## 编辑与导航

- 编辑视图始终将表格显示为网格。选中多格后按 `Delete` 或 `Backspace` 清空内容，不拆表；增删行列、对齐和复制表格使用表格上方的浮动工具条。
- 光标进入图片、块级公式或 Mermaid 时，源码在渲染结果上方显示。分栏视图左侧编辑源码、右侧只读预览，两侧独立滚动。
- 侧栏保留大纲、文件和最近。把鼠标移到文件行可重命名或删除；改名在原位输入，`Enter` 确认，`Esc` 取消。拖动手柄可以调整同目录内的顺序。
- 支持中文输入法、多标签、自动保存与草稿恢复。保存沿用原文件的编码和行尾格式；磁盘文件有外部改动时先提示。

| 快捷键 | 操作 |
|---|---|
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` / `Ctrl+4` | 编辑 / 源码 / 分栏 / 阅读 |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+W` | 新建 / 打开 / 关闭标签 |
| `Ctrl+S` / `Ctrl+Shift+S` | 保存 / 另存为 |
| `Ctrl+F` / `Ctrl+H` | 文内查找 / 替换 |
| `Ctrl+K` / `Ctrl+P` | 命令面板 / 快速打开 |
| `Ctrl+\` / `Ctrl+,` | 切换侧栏 / 设置 |
| `Ctrl+滚轮` / `Ctrl+0` | 缩放 / 恢复默认字号 |
| `Ctrl+Shift+E` / `Ctrl+Shift+P` | 导出 HTML / PDF |
| `Tab` / `Shift+Tab` | 表格内切换单元格 |
| `Enter` / `Shift+Enter` | 表格内移至下一行同列 / 在格内插入软换行 |

## 构建与维护

在 Windows 的 Rust MSVC 工具链下构建：

```powershell
cargo build -p antheia-app --release --offline
```

产物是 `target/release/antheia-md.exe`。依赖尚未缓存时，首次构建需联网并去掉 `--offline`。安装或更新见[发行流程](docs/RELEASE.md)。

- [架构与目录](docs/ARCHITECTURE.md)：源码、派生布局与 UI 的职责。
- [维护约定与验收顺序](AGENTS.md)：坐标、数据安全和测试要求。
- [性能基线](docs/PERF.md)与[验收文档](docs/fixtures/)：按对应环境复测，不将历史测量当作当前表现。
- [GPUI 本地补丁](vendor/gpui/PATCH.md)：Windows 构建、输入法、顶栏命中与提示气泡。
