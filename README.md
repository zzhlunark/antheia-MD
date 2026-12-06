# Antheia-MD

**本地优先 · 所见即所得的 Markdown 编辑器**

![License](https://img.shields.io/badge/license-MIT-blue.svg)
![Rust](https://img.shields.io/badge/Rust-2024-orange.svg)
![Platform](https://img.shields.io/badge/platform-Windows-blue.svg)
![Release](https://img.shields.io/github/v/release/zzhzhouzhou/antheia-MD.svg)

Antheia-MD 是用 Rust 和 GPUI 构建的原生 Markdown 编辑器。它没有 WebView、Electron 或浏览器内核，编辑视图直接显示排版结果，保存的始终是 Markdown 源码。

项目的核心不是「预览 Markdown」，而是把解析、排版、几何和绘制放在同一条管线上：源码偏移、屏幕光标、选区、命中测试和输入法候选框都来自同一份文档几何，因此不会出现「编辑处和预览处不一致」的问题。

![欢迎页](docs/screenshots/welcome.png)

## 功能

| 功能 | 说明 |
| --- | --- |
| 所见即所得 | 编辑视图直接呈现标题、列表、表格、代码、公式和 Mermaid；源码视图、分栏视图和阅读视图可随时切换 |
| 原生渲染 | GPUI 自绘窗口与文档管线，无 HTML 中间层 |
| 富内容 | 行内与块级公式、语法高亮、图片、Mermaid 流程图 |
| 表格编辑 | 网格化编辑、键盘导航、行列增删移动、对齐、多格复制粘贴与列宽调整 |
| 多文档 | 多标签、大纲、文件树、最近文件与命令面板 |
| 本地优先 | 自动保存、崩溃恢复、原子写入、编码与行尾保留 |
| 界面定制 | 深浅主题、字体、字号、侧栏、打字机模式与专注模式 |

![富内容](docs/screenshots/rich-content.png)

## 安装

### Windows 安装包

1. 打开 [GitHub Releases](https://github.com/zzhzhouzhou/antheia-MD/releases)。
2. 下载 `Antheia-MD-setup-<version>.exe`。
3. 运行安装程序，按需要关联 `.md` 文件。

### Windows 单文件版

1. 下载 Release 中的 `antheia-md.exe`。
2. 放到任意可写目录后直接运行。

配置与恢复数据保存在 `%APPDATA%\Antheia-MD`。

### 从源码构建

当前验收平台是 Windows。需要 Rust MSVC 工具链：

```powershell
git clone https://github.com/zzhzhouzhou/antheia-MD.git
cd antheia-MD
cargo build -p antheia-app --release --offline
```

产物位于 `target/release/antheia-md.exe`。依赖尚未缓存时，首次构建需要联网并去掉 `--offline`。

## 使用

常用操作：

- `Ctrl+N` / `Ctrl+O` / `Ctrl+W`：新建、打开、关闭标签。
- `Ctrl+1` / `Ctrl+2` / `Ctrl+3` / `Ctrl+4`：编辑、源码、分栏、阅读。
- `Ctrl+S` / `Ctrl+Shift+S`：保存、另存为。
- `Ctrl+F` / `Ctrl+H`：查找、替换。
- `Ctrl+K` / `Ctrl+P`：命令面板、快速打开。
- `Ctrl+\` / `Ctrl+,`：切换侧栏、打开设置。
- `Ctrl+T`：插入 3×3 表格。

完整快捷键与表格编辑操作见现有 README 历史版本和 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)。

## 架构

```text
Markdown Source
    ↓
Parsing · Block / Doc
    ↓
Layout · LinePlan
    ↓
Geometry · RowBox
    ↓
Native Rendering · GPUI
```

- `antheia-markdown` 解析 Markdown，并生成带源码区间的 AST。
- `antheia-layout` 生成排版单元、标记与文本偏移映射。
- `antheia-doc` 持有 Rope、选区、撤销栈、行几何和增量重解析结果。
- `antheia-io` 处理编码、行尾、原子写入与文件侦测。
- `antheia-app` 负责编辑器状态、渲染、输入、侧栏、标签、导出与设置。

设计约束：Rope 是文本唯一事实；`row_boxes()` 是屏幕几何唯一事实；全文坐标使用 UTF-8 字节偏移；只在输入法接口转换 UTF-16；内存中始终使用 LF，编码与行尾只在读写盘边界转换。

更多目录与职责说明见 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)。

## 开发

```powershell
cargo check --workspace --offline --all-targets
cargo test --workspace --offline
bash scripts/check-boundaries.sh
```

发布前还应运行：

```powershell
cargo build -p antheia-app --release --offline
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Blocks
```

维护约定与验收顺序见 [`AGENTS.md`](AGENTS.md)。当前项目暂不提供独立的 `CONTRIBUTING.md`；提交前请保持改动最小，并遵守现有边界检查。

## Roadmap

- [x] Markdown 解析与源码区间映射
- [x] 原生文档渲染与 WYSIWYG 编辑
- [x] 多文档标签、大纲与文件树
- [x] 表格编辑、公式、代码高亮与 Mermaid
- [ ] 更完整的排版控制与导出样式
- [ ] 动效与长文档性能继续优化

## License

本项目使用 [MIT License](LICENSE)。

## Acknowledgements

- [GPUI](vendor/gpui/PATCH.md)
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark)
- [ropey](https://github.com/cessen/ropey)
- [syntect](https://github.com/trishume/syntect)
- [resvg](https://github.com/linebender/resvg)
- [ratex](https://github.com/xudesheng/ratex)
- [merman](https://github.com/mermaid-js/mermaid)
- [notify](https://github.com/notify-rs/notify)
- [encoding_rs](https://github.com/hsivonen/encoding_rs)
