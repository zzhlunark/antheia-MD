# Antheia-MD —— Typora 的开源 GPUI 版本

> 无 WebView、无 Electron、无浏览器内核。单个进程自绘。

**Antheia**（Ἄνθεια）是希腊神话中的花神，anthos 即花。

- **Rust + GPUI**：GPUI 是 Zed 的 UI 框架。全 Rust、自绘、逐字形可控。
- **单文件便携**：`cargo build --release` 产物即用，免安装
- **中文优先**：CJK 回退链、UTF-8/UTF-16 输入法通道、字节制坐标系

## 为什么从 Slint 换到 GPUI

上一版（`../antheia-md-slint`）卡在一个 Slint 的硬约束上：
`TextStyle` 和 `StyledText::push_span` **不是公开 API**，
无法从 Rust 构造多段样式文本。

这直接否掉了 Typora 模型的核心动作 —— 把 `#`、`**`、`` ` `` 画成透明。
旧版只能退回「透明 `TextInput` 覆盖层 + 实测行高 + 祈祷两边像素一致」，
见 `../antheia-md-slint/docs/NEXT-PLAN.md` 的「硬伤 1/2/3」。

GPUI 提供 `TextRun` / `TextStyle` / `TextLayout` / `ShapedLine`，
而且——

> **`ShapedLine::with_len` 的文档原话是「useful if you are rendering
> text a as text b (e.g. rendering invisibles)」。**

上游自己就把这个场景写进了注释。

## 核心：一次 shaping，四个需求共用

```
for 行 in 可见行:
    WrappedLine = shape_text(text, font_size, runs, wrap_width)   ← 唯一的排版
    ├─ 画字形        line.paint(origin, …)
    ├─ 光标 x        layout.position_for_index(byte, line_height) → (x, y)
    ├─ 选区矩形      同上，取区间两端
    └─ 命中测试      layout.index_for_position(point, line_height) → byte
```

画出来的和点出来的出自同一套度量，**结构上不可能不一致**。

## 核心：marker 零宽 gap

不是「画成透明」，而是**根本不参与排版**。

`antheia_layout` 把 `#`、`**`、`` ` ``、`- ` 从显示文本里剔掉，
只在坐标系里记一条零宽 gap：

- 光标紧贴正文（Typora 手感），标题可以用任意字号字重
- 左右方向键**一次**跳过整个 marker
- 字节↔文本的映射由 `LinePlan::text_index` / `src_index` 负责，
  20 多个单测盯着它（其中一条往返不变量：
  `text_index(src_index(i)) == i`）

## 坐标系

**全文只有一种坐标：UTF-8 字节偏移。**
不存行号、不存 display column、不存 UTF-16。
只有在喂给输入法的那一层才转 UTF-16（`editor.rs` 的 `byte_to_utf16`）。

## 构建

```bash
# Linux 需要系统依赖
sudo apt install pkg-config libfontconfig1-dev libxkbcommon-dev \
                 libxkbcommon-x11-0 libxcb1-dev libudev-dev fonts-noto-cjk

cargo build --release                                    # Linux
cargo xwin build --release --target x86_64-pc-windows-msvc   # Windows
```

产物：`target/release/antheia-md`（Windows 为 `antheia-md.exe`）。

`cargo` 的 registry 已配置为 `rsproxy` 镜像，见 `~/.cargo/config.toml`。

## 运行

```bash
# 常规
./target/release/antheia-md

# 带性能探针（stderr 输出 + 界面角标）
ANTHEIA_PERF=1 ./target/release/antheia-md
```

### WSL 里没有硬件 GPU

WSL 没有 `/dev/dri`，只能跑 Mesa 的软件 Vulkan（lavapipe）：

```bash
env -u WAYLAND_DISPLAY VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json ./target/release/antheia-md
```

两个注意点：

1. **必须 unset `WAYLAND_DISPLAY`。** GPUI 的 `guess_compositor()` 只要看到
   `WAYLAND_DISPLAY` 就优先选 Wayland，而 WSLg 报的是它支持不了的版本，
   启动即 panic（`UnsupportedVersion`）。unset 之后走 XWayland 正常。
2. **软件渲染很慢**，截图工具基本不可用。所以性能数字走
   `ANTHEIA_PERF=1` 的 stderr 通道，不依赖看界面。

## 键盘

| 按键 | 功能 |
|---|---|
| `Ctrl+Z` / `Ctrl+Shift+Z` | 撤销 / 重做（文档级，区间增量） |
| `Ctrl+A` | 全选 |
| `Ctrl+←/→/Home/End` | 词级移动（Zed 的行内文本原语尚未接入，先留空） |
| `←` `→` | 逐字符移动，**一次跳过整个 marker** |
| `↑` `↓` | 跨行移动 |
| `Home` / `End` | 行首 / 行尾 |
| `Backspace` / `Delete` | 退格 / 删除（光标自动吸附到 marker 之外） |
| `Enter` / `Tab` | 换行 / 缩进 |
| `Esc` | 取消选区 |

## 目录

```
crates/
├── antheia-markdown/  Markdown → 块 AST，每个块带源码字节区间
├── antheia-doc/       文档核心：rope、撤销栈、光标/选区、命中测试
├── antheia-layout/    视觉行排版计划、marker 剔除、坐标映射
├── antheia-math/      TeX 子集排版引擎（待实现）
├── antheia-theme/     双主题 token、排版比例、对比度校验
├── antheia-io/        文件 / 编码 / 原子写 / 目录监视（待迁移）
├── antheia-ext/       导出 / 片段 / 键位 / 插件协议（待迁移）
└── antheia-app/       GPUI 层：自定义 Element + 视图 + 输入
```

铁律：`gpui::` 只允许出现在 `antheia-app`。
`scripts/check-boundaries.sh` 守住这条边界。

## 已知限制

诚实起见，先说清楚现在**做不到**什么：

- 没有文件打开/保存（`antheia-io` 尚未迁移）
- 表格、任务列表已能正确解析，但渲染只画到行内级
- 数学公式与 Mermaid 已预留 `SpanKind`/`BlockKind`，引擎未接
- 三种视图切换有枚举与提示条，UI 未接完
- 大纲侧栏与文件树未实现
- 无软件光栅化后端；Windows 走 D3D12，Linux/WSL 走 Vulkan

## 许可

MIT。GPUI 按 Apache-2.0 使用。
