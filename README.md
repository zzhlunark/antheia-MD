# Antheia-MD

花一般轻的 Markdown 编辑器。Rust + [GPUI](https://github.com/zed-industries/zed)，
对标 Typora 的排版与交互。

## 它是什么

一个 **WYSIWYG 的 Markdown 编辑器**：屏幕上看到的是排版后的结果，
但存的、复制的、粘到别处的仍然是可编辑的 Markdown 源码。

光标进入某个块时，那个块的标记（`##`、`- `、`|`）会自动露出来 ——
和 Typora 一样。切到源码视图则全部显示。

## 快捷键

| 键 | 作用 |
|---|---|
| `Ctrl+C` / `X` / `V` | 复制 / 剪切 / 粘贴（Linux 还支持**中键粘贴**） |
| `Ctrl+Z` / `Ctrl+Shift+Z` | 撤销 / 重做 |
| `Ctrl+A` | 全选 |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+W` | 新建 / 打开 / 关闭（有修改时确认保存） |
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | 编辑 / 源码 / 阅读视图 |
| `Ctrl+E` | 三种视图循环切换 |
| `Ctrl+S` / `Ctrl+Shift+S` | 保存 / 另存为 |
| `Ctrl+F` / `Ctrl+H` | 查找 / 替换（大小写、整词、正则） |
| `F3` / `Shift+F3` | 下一个 / 上一个命中 |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+K` | 粗体 / 斜体 / 行内代码 |
| `Ctrl+方向键` / `Ctrl+Home` / `Ctrl+End` | 按词 / 文首 / 文末移动 |
| `Ctrl+Backspace` / `Ctrl+Delete` | 按词删除 |
| `Ctrl+Shift+T` | 切换深色 / 浅色主题 |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 字号放大 / 缩小 / 复位 |
| `Ctrl+\` | 开关左侧栏（也可点标题栏最左边的图标） |
| `Tab` / `Shift+Tab` | 表格单元格跳转；普通文本缩进 / 反缩进 |

标题栏右侧显示保存状态，点击切换自动保存，开启时同时立即保存。
停止输入 **1.2 秒**后在后台自动写盘，沿用文件原有编码。

查找栏中 `Enter` / `Shift+Enter` 导航，替换栏中 `Ctrl+Enter` 替换当前命中、
`Ctrl+Shift+Enter` 替换全部；`Tab` 在两个输入框间切换，`Esc` 返回正文。
系统中的其他应用若占用了快捷键，可用模式控件切换视图。

复制的是 **Markdown 源码**，不是渲染后的文字 ——
所以粘到别处还是能编辑的 Markdown，星号和竖线都不会丢。
没有选区时复制当前整行（终端的惯例，方便把一行 Markdown 拎出来）。

## 功能

- **排版**：标题、段落、列表（多级缩进）、引用、表格、代码块、
  数学块、行内公式、Mermaid、分隔线、行内代码 / 粗体 / 斜体 / 删除线 / 链接；
  删除线为正文色 2px 实线，同类相邻引用 / 代码背景连续绘制
- **提示块**：`> [!NOTE]` / `[!TIP]` / `[!IMPORTANT]` / `[!WARNING]` / `[!CAUTION]`，
  标记独占引用第一行，分类底色、连续竖线与中文标题；激活后编辑原始源码
- **表格**：单元格级排版，列宽跨全表统一，表头底色，
  `---` / `:---:` 的左中右对齐，竖线与分隔行隐藏；方向键按字符 / 视觉行移动，Tab 切格；
  最后一格 Tab 自动加行，Enter 到下一行同列；工具栏增删行列和调整列对齐，一次操作一次撤销
- **任务列表**：编辑视图点击复选框切换状态，保持选区，可撤销 / 重做
- **侧栏**：大纲（按层级缩进，点击跳转）与同目录文件列表
- **主题**：深色 / 浅色双主题
- **阅读模式**：不显示任何 marker、不画光标、不接受输入
- **中文输入法**：走 `EntityInputHandler` 完整协议
  （组字 / 提交 / 候选框定位）
- **智能编辑**：字素级导航与删除、按词操作、双击选词 / 三击选行；
  列表与任务续写、有序编号递增、空项退出、引用与代码缩进保留
- **查找替换**：后台防抖搜索、命中高亮、正则捕获组替换；全部替换一次撤销
- **代码高亮**：Syntect 按代码块缓存，后台更新跨行语法状态；显示语言名，未知语言回退到普通代码
- **块级媒体**：RaTeX 公式、Merman Mermaid、本地 PNG/JPEG 等位图；
  可见区异步加载、64MiB 位图缓存，编辑块时显示源码
- **行内公式**：`$...$` 后台排版，按基线参与正文 / 表格布局与折行；
  激活块显示源码，渲染失败保留文本，128 项 / 16MiB 缓存
- **文件安全**：新建、原生打开 / 另存为、关闭确认；后台编码与原子保存，
  写盘失败保留原文件，避免旧文件的保存回调污染新文件状态

## 架构上的几条硬规矩

这几条都是踩过坑之后加上的，改动时请先读 `docs/`。

### 几何只有一个来源

`antheia_doc::row_boxes()` 一次算出「哪些行可见」与「每行在窗口里的位置」。
绘制、光标、选区、命中测试、IME 候选框定位**全部读同一份 `RowBox`**。

早先这些各算各的，于是：列表行光标横向偏一整个缩进、
滚动越远纵向偏得越多、候选窗飞到内容区左上角。

### 坐标系只有 UTF-8 字节偏移

只有 `EntityInputHandler` 的 IME 边界转 UTF-16。

⚠️ ropey 的 `Rope::slice()` 收的是**字符**下标，`byte_slice()` 才是字节下标。
写错时 ASCII 恰好正确，一遇中文就 panic —— 而且崩在 IME 回调里。

### gpui 的滚动偏移是「平移量」，不是「滚了多少」

`ScrollHandle::offset()` 范围是 `[-max, 0]`，offset 越负 = 滚得越下。
`row_boxes` 要的是非负距离，两者差一个负号。

搞反的后果不是「差几像素」：
- 传负值 → 整屏空白
- 用 `[0, max]` 去夹 → **每个合法位置都被夹回 0，完全不能滚动**

转换收敛在 `doc_view::scroll_distance()`，有单测钉着。

### 绘制顺序是硬要求

```
块底色 → 选区 → 文字 → 光标
```

代码块的底色是不透明的，光标要是排在它后面画就会被整个盖掉
（症状：代码块里没有光标）。

## 构建

### Windows

WSL 里开发，`scripts/build-windows-native.sh` 通过 interop 调
Windows 上的 cargo 出 release，产物自动拷到桌面。

```bash
./scripts/build-windows-native.sh
```

那台 Windows 没装 Windows SDK（没有 `fxc.exe` / `rc.exe`）。
绕过办法写在 `vendor/gpui/PATCH.md` 与 `docs/PLAN.md` 里。

### Linux / 开发

```bash
cargo build -p antheia-app
cargo test --workspace
```

Windows 原生可直接运行 `cargo build -p antheia-app --release --offline`。
交互验收用 `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1`，
它只操作自己的测试实例和 `target/native-smoke/` 下的副本。
本轮块渲染截图检查可用同一脚本加 `-Blocks`，截图在 `target/blocks-smoke/`。

## 性能

```bash
./scripts/bench.sh            # 默认 500 / 2000 / 8000 行
./scripts/bench.sh 20000
```

基线与结论见 [`docs/PERF.md`](docs/PERF.md)。两条硬指标：

- **重绘耗时与文档长度无关**（500 行和 20000 行都是 ~75µs）
- **布局近线性**（曾经是 O(行²)，20000 行要 336ms，现 13ms）

## 目录

```
crates/
  antheia-markdown/   pulldown-cmark → 带源码区间的 AST
  antheia-layout/     AST + 源码 → 每行的排版计划（marker 剔除在此）
  antheia-doc/        文档模型、几何（row_boxes）、滚动不变量
  antheia-io/         编码探测、原子写、文件列举
  antheia-theme/      双主题 + WCAG 对比度
  antheia-math/       RaTeX 公式排版与内嵌字形 SVG
  antheia-app/        GPUI 绘制与输入（gpui 只在这里出现）
vendor/gpui/          打过补丁的 GPUI 源码（见 PATCH.md）
```

`scripts/check-boundaries.sh` 保证下层 crate 不出现 gpui 引用与文件 IO。

## 后续计划

对标 Typora 的完整清单、每项的难点与性能代价见
[`docs/ROADMAP.md`](docs/ROADMAP.md)；加新功能前请先读
[`docs/CONVENTIONS.md`](docs/CONVENTIONS.md)（图标风格、动效不许为性能让步、
分层铁律）。

**打字路径不再是红灯**：增量排版（内容寻址的单元复用）、增量解析
（块级重解析）、脏块直通（把「只有第 i 个块变了」传给排版层）都已完成
—— 20000 行 / 741KB 实测每次按键 **15.5ms → 0.72ms**（`parse` 0.24ms +
`plan` 0.40ms），光标移动 **9.1ms → 2.8ms**（Windows 原生，见
[`docs/INCREMENTAL.md`](docs/INCREMENTAL.md) §5）。
2026-10 的补充优化已让光标切块只重排前后活跃块，二分定位块与行。
同一 Windows dev 基准（20,002 行 / 741,081 字节）最新测得核心输入 **646µs**、
跨块光标移动 **4µs**；首次测量分别为 670µs、7µs。
这不是按键到屏幕的完整延迟，详见 [本轮记录](docs/OPTIMIZATION-2026-10.md)。

## 已知限制

- Split 视图没实现（Read 已实现，视图切换在编辑/源码/阅读之间循环）
- 不支持远程图片、图片拖拽 / 尺寸编辑、SVG 图片文件
- HTML / PDF 导出、设置持久化、最近文件、文件重命名 / 删除尚未实现
- 大纲折叠 / 自动滚动尚未实现；提示块当前支持 GFM 五种类型，不支持自定义标题 / 折叠语法
- 表格自然列宽最多测量前 300 行；单元格暂不折行，超宽表格的水平滚动与拖动列宽仍待完善
- 滚动帧率只在 WSL 软件渲染下量过，**Windows 真机还没量过**；
  排版/解析数字则是 Windows 原生实测（见 `docs/INCREMENTAL.md` §5）
