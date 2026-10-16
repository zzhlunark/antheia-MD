# Antheia-MD（GPUI 版）· 计划与现状

> 定位：**Typora 的开源 GPUI 版本**。无 WebView、无 Electron、单进程自绘。

## 一、为什么换栈

上一版（`../antheia-md-slint`，Rust + Slint）卡在一个 Slint 的硬约束上：
`TextStyle` 与 `StyledText::push_span` **不是公开 API**，无法从 Rust 构造
多段样式文本。

这直接否掉了 Typora 模型的核心动作 —— 把 `#`、`**`、`` ` `` 画成透明。
旧版只能退回「透明 `TextInput` 覆盖层 + 实测行高 + 祈祷两边像素一致」，
见 `../antheia-md-slint/docs/NEXT-PLAN.md` 的「硬伤 1 / 2 / 3」。
其中「硬伤 3：两套 Shaping 只能靠截图验证」是**结构性**问题，
在 Slint 上无解。

GPUI 的关键证据在它的源码注释里：

```rust
// gpui-0.2.2/src/text_system/line.rs
/// Override the len, useful if you are rendering text a
/// as text b (e.g. rendering invisibles).
pub fn with_len(mut self, len: usize) -> Self
```

上游自己就把「渲染不可见文本」写进了 API 注释。

## 二、两个核心设计

### 2.1 一次 shaping，四个需求共用

```
for 行 in 可见行:
    WrappedLine = shape_text(text, font_size, runs, wrap_width)   ← 唯一的排版
    ├─ 画字形        line.paint(origin, …)
    ├─ 光标 x        position_for_index(byte, line_height) → (x, y)
    ├─ 选区矩形      同上，取区间两端
    └─ 命中测试      index_for_position(point, line_height) → byte
```

画出来的与点出来的出自同一套度量，**结构上不可能不一致**。
旧版的「硬伤 3」在这里不是被修好，而是**不存在**。

依据：`ShapedGlyph.index` 就是原文的字节下标，
`LineLayout` 直接提供 `index_for_x` / `x_for_index` / `position_for_index`。

### 2.2 marker = 零宽 gap，不是透明色

「画成透明」的硬伤是：marker 的字体与字号必须与正文一致才不会错位，
于是「加粗标题」立刻错位（旧项目硬伤 2）。

本项目的做法是 **marker 根本不参与排版**：

- `antheia_layout` 把标记从显示文本里剔除，只在坐标系里记一条零宽 gap
- 于是标题可以用任意字号字重，光标紧贴正文
- 左右方向键一次跳过整个 marker
- 代价：字节↔文本映射要自己算 → 41 个单测盯着，
  其中核心往返不变量是 `text_index(src_index(i)) == i`

## 三、坐标系

**全文只有一种坐标：UTF-8 字节偏移。**
不存行号、不存 display column、不存 UTF-16。
只在喂给输入法的那一层转 UTF-16。

理由：行号在编辑时全部失效；UTF-16 对中日韩不直观；
这几层里任何一处坐标系不一致都表现为「光标系统性偏一点」，极难排查。

## 四、红线与实测

| 指标 | 红线 | 实测 | 状态 |
|---|---|---|---|
| 打开小文档（24 行） | < 5 ms | **72 µs** | ✅ |
| 打开 1032 行中文（97 KB） | < 50 ms | **1.63 ms** | ✅ |
| 20000 行每键 | — | **455–670 µs** | ✅ |
| 光标切块（20000 行） | — | **2–3 µs** | ✅ |
| 排版单元复用率（20000 行） | — | **14991/14992 = 100%** | ✅ |
| 单位行内存（`LinePlan`） | — | 248 B × 行数（20000 行 ≈ 4.7 MiB） | ⚠️ 已知 |
| Windows release 产物 | — | **8.1 MB** | ✅ |
| 分层边界 | `gpui::` 只在 `antheia-app` | 通过 | ✅ |
| 常驻内存（Windows，release） | < 100 MB | **67–89 MiB**（视文档） | ✅ |
| 输入延迟 p95 | < 8 ms | 待测（无交互桌面） | ⏳ |
| 5000 行滚动 | 满帧 | 待测（无交互桌面） | ⏳ |

> 实测环境：WSL2 / lavapipe 软件 Vulkan / **dev profile（`opt-level=1`）**。
> release 会更快。
> `Document::new` 里之前把 `layout_us` 写死 0，等于没测，已修（有单测守着）。
>
> 内存数字来自 Windows 原生 release 进程实测（`WorkingSet64`）：
> 空文档约 67 MiB，含侧栏与长文档约 89 MiB。
> 「输入延迟 p95」与「5000 行滚动满帧」两项**没有交互式桌面无法测**，
> 一直挂着 —— 不要再假装它们是「待办」，除非有能跑的图形会话。

## 五、阶段状态

### 阶段 0 · Spike —— ✅ 通过

gpui 0.2.2 **在 Windows 上有三个上游缺陷**，都已被绕过：

| # | 症状 | 根因 | 绕过方式 |
|---|---|---|---|
| 1 | `无法定位程序输入点 TaskDialogIndirect` | manifest 没嵌 → 加载器绑到 legacy comctl32 v5，而 gpui 导入的符号只在 v6 | `crates/antheia-app/build.rs`：Linux 上用 `llvm-rc` 生成 `.res` 并提交进仓库，构建时链给链接器 |
| 2 | `Error creating DirectWriteTextSystem`（**报错与病因无关**） | debug 构建运行时用 `env!("CARGO_MANIFEST_DIR")` 去磁盘读 HLSL，交叉编译时那路径在目标机上不存在 | `vendor/gpui`：`D3DCompileFromFile` → `D3DCompile`（从内存）+ `include_str!` |
| 3 | release 交叉编译走不通 | release 需要 `fxc.exe` 预编译着色器 | `[profile.release] debug-assertions = true`，让 gpui 走 #2 那条路 |

三者的共同根源都是 gpui 的 `build.rs` 用 `#[cfg(target_os = "windows")]`
判断**宿主**而不是**编译目标**。

#### 现在有两套构建

```bash
# A. WSL 交叉编译（快，dev profile，用于快速迭代与 Linux 侧验证）
cargo xwin build -p antheia-app --target x86_64-pc-windows-msvc

# B. Windows 原生 release（慢 6 分钟，出给用户用的干净产物）
#    项目需在 C:\ 盘（NTFS），见 scripts/build-windows-native.sh
```

**B 出来的产物：8.1 MB，GUI 子系统（无黑窗），全部依赖都是 Windows 系统 DLL。**



- `gpui 0.2.2` 从 crates.io 解析，**零 git 依赖**（100 个依赖全在 registry）
- Linux 编译通过、运行通过（WSLg + lavapipe）
- Windows 交叉编译通过，产出 12.5 MB exe
- 确认 `ShapedLine::with_len` 的语义、`ShapedGlyph.index` 是字节下标
- **确认 Windows 走 D3D12（`directx_renderer.rs`），不需要 Vulkan 驱动**

### 阶段 1 · 骨架 + WYSIWYG 单行 —— ✅ 代码就绪，**待你验收**

- `antheia-markdown`：块 AST + 源码字节区间（36 测试）
- `antheia-layout`：物理行排版、marker 剔除、坐标映射（41 测试）
- `antheia-doc`：rope、增量撤销、光标/选区、命中测试（39 测试）
- `antheia-theme`：双主题 token + WCAG 对比度校验（10 测试）
- `antheia-io`：BOM/UTF-16/GB18030 编码侦测、原子写、目录列举（17 测试）
- `antheia-app`：自定义 Element、自绘、光标/选区、IME 接线、文件打开

### 阶段 2~7 —— ✅ 实际已完成（本节曾是「未开始」，已过时）

下面这些在原始计划里列作「未开始」，但都已经做完并各有测试：

| 项 | 状态 |
|---|---|
| 块渲染（列表/引用/代码块/表格） | ✅ 含表格增删行列、列对齐、拖动列宽、单元格折行、宽表横向滚动 |
| 大纲侧栏 / 文件树 / 最近文件 | ✅ 含滚动高亮、折叠、虚拟化 |
| 三种视图切换（所见即所得 / 源码 / 分屏） | ✅ 分屏按物理行虚拟化、独立滚动 |
| 数学引擎 | ✅ RaTeX 块级 + 行内，基线/折行/表格布局 |
| Mermaid | ✅ Merman 真正渲染为图，后台限流与超时 |
| 查找替换 / 项目搜索 | ✅ 大小写/整词/正则/捕获组；侧栏扫目录 |
| 图片 | ✅ 本地位图、拖拽插入、粘贴剪贴板、PDF 嵌入与压缩 |
| 性能收口 | ✅ 增量排版、内容寻址复用、缓存分片 |

**当前真正的缺口**（照 ROADMAP 表格为准，不在这里重复）：
远程图片（项目里完全没有 HTTP 客户端）、图片视觉化尺寸编辑、
`LinePlan` 瘦身（248 B/行，20000 行约 4.7 MiB）、
多标签/多窗口、分页的孤行寡行精细控制。

## 六、踩过的坑（14 个，都在源码注释里，留着别删）

1. **`xattr 0.2.3` 在 Linux 上编译不过** — libc 从 0.2.183 起删掉了
   Linux 的 `ENOATTR`。版本被 gpui 传递依赖锁死，本地 patch。
   见 `vendor/xattr/PATCH.md`。
2. **`gpui` 无法从 Linux 交叉编译到 Windows 的 release** — 它的 `build.rs`
   用 `#[cfg(target_os = "windows")]`（**宿主**判断，不是目标）决定要不要
   跑着色器编译；而着色器需要 `fxc.exe`。
   debug 构建绕开了（`include!` 在 `#[cfg(not(debug_assertions))]` 后面，
   且 debug 下改用 D3DCompile 运行时编译 HLSL）。
   → **Windows 验收用 dev profile 构建。**

3. **同一个宿主判断还导致 exe 缺 application manifest，Windows 上直接起不来。**
   症状：
   ```
   无法定位程序输入点 TaskDialogIndirect 于动态链接库 antheia-md.exe 上
   ```
   根因：gpui 从 `comctl32.dll` 导入 `TaskDialogIndirect`，而该符号**只存在于
   comctl32 v6**（Side-by-side 公共控件集）。v6 必须由应用 manifest 的
   `<dependency>` 声明才会加载；不声明就绑到 `system32` 里 legacy v5，
   程序在进入 `main` 之前就被加载器拒绝。
   gpui 自带的 `resources/windows/gpui.rc` 本来会嵌这个 manifest，但同样因为
   宿主判断被跳过。
   → **自己嵌**：`crates/antheia-app/build.rs` 用 `llvm-rc` 把
   `windows/antheia.rc` 编成 `.res`，再 `cargo:rustc-link-arg-bins` 交给链接器。
   顺带解决了 DPI 感知（PerMonitorV2，高分屏文字不再发虚）。
   → `scripts/build-windows.sh` 每次构建后校验 `.rsrc` 里有没有
   `RT_MANIFEST`，缺了就直接失败，别再让人去 Windows 上试才发现。
4. **debug 构建的 gpui 会在运行时从磁盘读 HLSL，交叉编译必挂。**
   症状：`Error creating DirectWriteTextSystem`（**报错与病因完全无关**）。
   根因：`build_shader_blob` 用 `env!("CARGO_MANIFEST_DIR")` 拼出
   HLSL 的**绝对路径**再 `canonicalize()`。这个常量是编译期烤进去的，
   交叉编译时指向**编译机**上的 cargo registry 路径，在目标机上不存在。
   → 本地 patch 改成 `D3DCompile`（从内存编译）+ `include_str!`。
   见 `vendor/gpui/PATCH.md`。

   教训：**排查时我先怀疑了 DirectWrite 的系统版本要求**
   （`IDWriteFactory5` 需要 Win10 1607+），方向完全错了。
   是「报错信息误导」造成的 —— gpui 用 `err.to_string()` 把 anyhow 的
   source 链吞了。以后遇到 gpui 的报错，要去看 `.context(...)` 链上
   每一层的源码，而不是在错误字符串上做文章。

5. **Ubuntu 没有 `clang-cl`** — `ring` 的 build.rs 找这个名字。
   `/usr/local/bin/clang-cl` 包了一层 `clang --driver-mode=cl`。
6. **WSL 里必须 unset `WAYLAND_DISPLAY`** — 否则 GPUI 优先选 Wayland，
   而 WSLg 报的版本它不支持，启动即 panic（`UnsupportedVersion`）。
7. **`ropey` 的 `remove`/`insert` 收的是字符下标，不是字节** — 直接喂字节区间会 panic。
8. **撤销方向上 `old`/`new` 写反了** — 一个纯插入的撤销会变成「再插一遍」，
   文档翻倍。
9. **`src_index` 用 `>` 而非 `>=` 判 gap** — 会把粗体开头的打字位置
   映射到 `**` **内部**，结果是 `*a*b*`。
9. **pulldown-cmark 的 `Event::Code` 区间含反引号** — 不剥掉的话屏幕上会冒出 `**粗`。
11. **`all_source_lines` 把末尾换行算成多一行** — 每份以 `\n` 结尾的文档
   都会凭空多一行，光标能停到文档外。
12. **外层列表项的 `src` 横跨嵌套内容** — 取「覆盖该行的块」时必须挑
    最具体的那个，否则内层永远拿不到自己的缩进。
13. **一个块可能同时有 `inlines` 和 `children`** — 「有 inlines 就当叶子、
    否则就递归」这种二选一会把整棵子树丢掉。
14. **编码侦测不能用「高位字节落在 CJK 区间」** — `0x4E..=0x9F` 把大部分
    小写 ASCII 字母也包住了，纯 UTF-8 文件会被误判成 UTF-16。
    纯 ASCII 的 UTF-8 是最常见的情况，宁可认不出也不猜错。

## 七、纪律（从旧项目继承）

1. **没按过的键不许写进「已完成」。** 上一轮把「点一下能打字」当「能编辑」，
   交付后被报了 5 个「根本没法用」。
2. **没量过的数字不许写进结论。** 上一轮差点因为「猜 syntect 占一大块」
   删掉一个依赖，量完发现普通文档不到 2 MB。
3. 阶段结束给一个 Windows exe + 三条数字（RSS / 打开耗时 / 输入延迟），
   用户自己按一遍手感。
4. `scripts/check-boundaries.sh` 守住分层。
