# Antheia-MD

花一般轻的 Markdown 编辑器。Rust + [GPUI](https://github.com/zed-industries/ged)，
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
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | 编辑 / 源码 / 阅读视图 |
| `Ctrl+E` | 三种视图循环切换 |
| `Ctrl+S` | 立即保存（`Ctrl+Shift+S` 切换自动保存） |
| `Ctrl+Shift+T` | 切换深色 / 浅色主题 |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 字号放大 / 缩小 / 复位 |
| `Ctrl+\` | 开关左侧栏（也可点标题栏最左边的 ☰） |

标题栏右侧有保存状态（已保存 / 未保存 / 保存失败），点一下可立即保存。
停止输入 **1.2 秒**后自动写盘。
| `Tab` / `Shift+Tab` | **在表格单元格里跳转**（不在表格里时插两个空格） |

复制的是 **Markdown 源码**，不是渲染后的文字 ——
所以粘到别处还是能编辑的 Markdown，星号和竖线都不会丢。
没有选区时复制当前整行（终端的惯例，方便把一行 Markdown 拎出来）。

## 功能

- **排版**：标题、段落、列表（多级缩进）、引用、表格、代码块、
  数学块、Mermaid、分隔线、行内代码 / 粗体 / 斜体 / 删除线 / 链接
- **表格**：单元格级排版，列宽跨全表统一，表头底色，
  `---` / `:---:` 的左中右对齐，竖线与分隔行隐藏
- **侧栏**：大纲（按层级缩进，点击跳转）与同目录文件列表
- **主题**：深色 / 浅色双主题
- **阅读模式**：不显示任何 marker、不画光标、不接受输入
- **中文输入法**：走 `EntityInputHandler` 完整协议
  （组字 / 提交 / 候选框定位）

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
  antheia-math/       数学块（**空壳**，只占位等依赖）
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
现在唯一剩下的 O(全文) 路径是**光标移动**，见 ROADMAP 建议顺序第 3 项。

## 已知限制

- Split 视图没实现（Read 已实现，视图切换在编辑/源码/阅读之间循环）
- 数学块与 Mermaid 只识别不渲染（`antheia-math` 还是空文件）
- 滚动帧率只在 WSL 软件渲染下量过，**Windows 真机还没量过**；
  排版/解析数字则是 Windows 原生实测（见 `docs/INCREMENTAL.md` §5）
