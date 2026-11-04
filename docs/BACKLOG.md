# 待办清单（2026-10-24 三路审计）

本文是把三轮深度审计的发现合并、去重、按"用户踩到的严重度 × 频率"重排后的
唯一清单。**动手前先看这里，不要各自记在别处。**

## 来源与可信度

| 来源 | 覆盖范围 | 状态 |
|---|---|---|
| 功能面审计 | 键位、标题栏、命令面板、设置、各面板 vs Typora/Obsidian | 代码推断 |
| 性能/内存审计 | 热路径、缓存、分配、测量缺口 | 代码推断（数字来自既有 PERF.md） |
| UX 审计 | 绘制/事件/侧栏/浮层逐路径 | 代码推断，未运行 GUI |
| Lead 复核 | 三路审计的每一条 | **2026-10-24 晚重新逐条对照源码** |

**可信度说明**：标 ✅ 的是逐条读过源码确认**已经修好**的；标 ⚠️ 的是审计
结论成立但需要真机确认表现；标 ❓ 的是只有 grep 级证据。

> ⚠️ **2026-10-24 晚的重要更正**（2026-10-30 复核）
>
> 上一版本文里 19 条标了 ✅，但那时**一条都没有真正修**（标记写早了）。
> 已全部去掉。现在的状态口径是：
>
> - `☑` + 「已修」= 改过源码、有测试守着、提交在 git 里
> - `☐` = 没修
>
> **2026-10-30 复核：A1-A4、B1-B5、U1-U4、S1-S6、P1/P1b 全部已修**，
> 性能清单 P0（PERF-01..06）与 P1（PERF-07..09）也全部收口。
>
> **2026-11-04 复核**：P3 最后一条 CRLF 已修（行尾在读写盘边界归一化 /
> 还原）；F-04、F-06、F-07~F-10 也早已完成，见
> `docs/ARCHITECTURE_ROADMAP.md` §4。`PaintedRow` 深拷贝与 PERF-07
> 都是「实测后决定不改」（4.7µs/帧、2ns/行）。**功能与性能清单至此
> 全部收口**，剩下的在发行轨道，见文末。

---

## 已完成 · 2026-10-30 去掉所有行平滑，只留光标平滑

用户原话：「我发现现在有些操作还是会导致行平滑过渡，去掉所有的行平滑
移动，只保留光标的平滑」。

删掉的是**两套**平滑，它们是同一类观感：

1. **`LineShift`（行位移动画）** —— 整个模块删除。回车插行、方向键换行
   时让行「滑」到新位置。它的存在依赖一套「行内容身份 → 上一帧 y」
   的配对算法（`LineIdentity` + `sample_line_tops` + `report_line_shifts`），
   约 400 行，全部随之删除。设置面板里的「行滑动」四档（关/快/适中/慢）
   与 `settings.line_shift_tau_ms` 一并去掉。
2. **滚动平滑动画** —— `scroll_target` + `ensure_scroll_anim` 的
   16ms ticker、以及配套的 `detect_user_scroll`（用户接管判定）。
   滚动在视觉上就是「整屏的行一起滑」，与行位移是同一类东西。
   现在 `jump_scroll_to` 直接落位。

**保留 `CaretAnim`**：它管光标那**一个点**的位置，与行/滚动无关。
定时器仍按它的 `next_tick_ms` 排帧。

### 顺带修好的一个真 bug

`sync_split_scroll` 的首次基线记录**只记不校准**：

```rust
let Some((last_right, last_left)) = self.split_sync else {
    self.split_sync = Some((right_top, left_top));
    return;                    // ← 两边不一致也不管
};
```

早先这没问题，因为右栏是**渐进**滚动，每帧 `right_top` 都在变，
下一帧必然触发同步分支。平滑滚动删掉之后右栏变成一次落位，于是：

- 第 1 帧：记基线 `(70, 0)`，返回
- 第 2 帧：`right(70) == last_right(70)` 且 `left(0) == last_left(0)`
  → 走最后那个 `else`，**永远不同步**

表现为「切到分栏，左栏停在第一行」。改成首次记录时若有差异就以右栏
为准对齐一次。这个 bug 是删动画才暴露出来的 —— 之前被渐进过程掩盖着。

---

## 已完成 · 2026-10-30 用户报的三条 + P1 收口

### `$$...$$` 多行公式不显示（两个独立 bug 叠加）

用户原话：「这种多行公式，现在不显示了」。查下来是**两层**问题，
只修一层还是看不见：

1. **排版层不渲染**。`MathBlock` 走 `is_literal` 分支，和代码块一样只
   `push(raw, SpanKind::Marker, InlineStyle::NONE)`。而 app 层找公式的
   判据是「run 带 `style.math`」（`inline_math::ranges`）—— 于是整块
   公式被当等宽文字画出来。修法：整块 `literal` 塞进**一个**内容行的
   一个 math run，其余内容行留空。**不能每行各标一次** —— 物理行一条条
   排，那样一块三行公式会渲染成三个独立图片（`\frac` 的分子分母被切开、
   `\sum` 的上下限丢掉）。
2. **前缀块污染旗标**。`in_paragraph_extra` 只在 `TagEnd::Paragraph` 里清，
   而标题 / 列表 / 代码块 / mermaid 的结束**都不走那个分支**。于是
   `# 标题` → `$$...$$` 这条最常见的顺序会让公式退化成普通段落。
   症状是「有时能显示有时不能」，取决于公式前一个块是不是段落。
   修法：在**段首**重置（旗标的语义就是「本段含非公式内容」）。

### `==高亮==` 标记原样显示

工具栏有高亮按钮、解析层也标了 `style.highlight`、渲染层
`decorations_for` 也读它 —— 断点在中间的**标记隐藏**：`left_marker_len`
与 `right_marker_len` 没有 `highlight` 分支，所以 `==` 留在可见文字里，
用户看到的是 `==文字==` 而不是高亮块。

同一条漏掉的还有 **`sup` / `sub`**（GFM 上标下标）：`词 ^上标^ 词`
里的 `^` 也会原样显示。两个都补上了。

### 未保存不让关窗口

两处都是「直接拒绝」而不是「给选择」：
- `request_close_tab` 弹 toast「有未保存的修改，先保存再关闭」，什么都不做
- `request_file_action(Close)` 在别的标签有脏时同样只弹 toast

改成与 Typora / VS Code 一致的确认框：
- 关标签：保存 / 不保存 / 取消
- 关窗口：**保存全部** / 不保存 / 取消（逐个标签存，存完才关）

「保存全部」是串行的：文档实体只在活动标签上有一份真值，保存必须
`switch_tab` 把真文档换到 `self.doc`；异步保存一次只能一个，由保存
成功的回调驱动队列。

### 顺带修好的

- **`==高亮==` / `^上标^` / `~下标~` 的标记隐藏**（见上）
- **恢复快照去掉 16MiB 上限**（F-04）

---

## 已完成 · 回车闪烁链路（2026-10-24 晚，不在原审计里）

用户报「打换行会有明显的闪烁」，前后四轮才修干净。完整因果链记在这里，
**以后动这几处代码前先读一遍**：

| 提交 | 修的是什么 |
|---|---|
| `cf3a477` | `set_line_metrics_batch` 把折行**总高**当「单行高」比较 → 每个折行行都写进 `measured_heights` → 每按键重建 15000 项 `old_spans`。顺手加了 `measured_height_lines()` 活体探针 |
| `ffd5b02` | 折行数在行数变化时被整份 `fill(1)` → 整屏折行段落塌陷一帧。加 `shift_wrap_counts` 平移 |
| `3b6bee7` | 平移的 `pivot` 取自 `dirty`，而 `dirty` 只在增量重解析成功时才有 → 回车走全量 `parse` 时 `dirty = None` → 编辑点被当第 0 行 → 整份错位。改用 `pending_edit.start` |
| `03f3d54` | `after_edit` 在折行数上报**之前**就滚动/采样 → 按错几何滚一下再弹回。改为 `scroll_follow_pending`，推迟到 `doc_view` 上报之后 |
| `6bd348b` | 折行数搬运不守恒（劈开折 3 行的段落 → 3 行被整体搬走，凭空多一整行）→ 改成按 `1 + delta` 分摊；滚动不再「收敛到半路」，结构编辑直接落位 |
| `beafe9d` | 结构编辑仍在播行位移动画，而位移里夹着 `block_gap`（空一行会多一份）→ 改成只刷新采样基准、不播动画 |

**教训（两条，都值得记）**：

1. **`measured_heights` 的误记一直在掩盖别的 bug**。它让 `reindex` 用实测总高
   覆盖 `line_h`，`height_at` 于是根本不看 `line_visual` —— 折行数怎么错都
   不显现。修掉误记后，底下三个真 bug 一次性暴露。**改动这类「兜底覆盖」
   逻辑时，要预期会露出被它压住的问题。**
2. **几何有两段式就一定会闪**。折行数只有 app 层排完字才知道，文档层在
   编辑那一刻只能近似。任何依赖文档几何的动画/滚动**都必须等到上报之后**
   再做。现在 `after_edit` 用 `lines_changed` 判断，结构编辑走
   `scroll_follow_pending` → `doc_view::paint` 里折行上报之后处理。

诊断接口（保留，以后还会用）：`ANTHEIA_REPRO=1` 逐帧打印
`lines / visual / consistent / total_h / offset / shift_lines / measured / rev`；
`Document::visual_lines_total()`、`wrap_state_consistent()`、
`measured_height_lines()`、`block_gap_for_test()`、`block_count()`。

---

## P0-A · 会丢数据（4 条）

### ☑ A1. 项目搜索跳转丢弃未保存改动 ✅ **已修**

`view_state.rs:196` 在"命中文件不是当前文档"时直接调 `open_path`，绕过了
`request_file_action`（`files.rs:129`）里的脏检查提示。其它所有打开路径
都走那个函数。

- **现象**：有未保存改动 → 在侧栏搜索里点另一个文件的命中 → 当前编辑原地消失
- **掩盖条件**：开了自动保存、且改动已经落盘时不明显
- **修法**：改走 `FileAction::Open`，保留 `pending_goto_line`（`install_document`
  本来就会消费它，见 `view_state.rs:190` 的注释）
- **规模**：小

### ☑ A2. 外部修改被自动保存无声覆盖 ✅ **已修**

`external_warning` 只在 `files.rs:512` 置位、`mod.rs:2532` 用来画横幅；
`save()`（`files.rs:633-700`）从头到尾不检查它。`external_stamp` 也只在
检测路径（`files.rs:503`）使用，写入路径不比对。

- **现象**：在别的编辑器改了同一个文件 → 这里弹横幅 → 自动保存到点，外部那版被覆盖
- **修法**：`save()` 写盘前比对 `external_stamp`；不一致就中止自动保存，
  横幅上给「重新加载 / 用当前内容覆盖」两个明确选择
- **规模**：小

### ☑ A3. 未命名草稿的崩溃恢复只有一个槽位 ✅ **已修**（含 F-03 恢复列表）

`recovery.json` 是单个共享文件（`session.rs:216`），每个窗口每次编辑都覆盖它；
`install_document` 切换文档时还会 `clear_recovery()`（`files.rs:398`）。

**修法分两步**：先按窗口分槽位（`recovery-<slot>.json`），再把「恢复列表」
补上 —— 横幅现在会说清还有几份、点一下全部恢复成标签页。早先另一个窗口的
草稿虽然躺在磁盘上，界面上完全没有入口能找到它。

- **现象**：开两个窗口各写一份未命名草稿 → 崩溃后只能恢复最后写的那一份
- **修法**：按窗口/文档 id 分文件；恢复时列出全部
- **规模**：小

### ☑ A4. 重命名是隐藏模态 ✅ **已修**

`start_rename`（`files.rs:225`）设置的 `rename_target` 在点击正文时不清除，
而 `keys.rs:109` 在 `rename_target.is_some()` 时**全局**截获 Enter。

- **现象**：开始改名 → 点回正文继续写 → 按 Enter → 换行没出现，文件被改名
- **修法**：点击正文/失焦时取消；或要求重命名输入框真的有焦点
- **规模**：小

---

## P0-B · 会卡住操作或误改文档（5 条）

### ☑ B1. 表格选择器没有退出路径 ✅ **已修**

`format_bar.rs:317` 的注释写着"点空白处收起"，但最外层的
`on_mouse_down`（`:320-323`）只调用了 `cx.stop_propagation()`，
**从不把 `table_grid_open` 置 false**。

- **现象**：打开 8×8 表格网格、改主意不想插了 → 点哪儿都没反应（事件被这层吞掉），
  编辑器失去点击响应。只有"点一个格子"或"再点一次工具栏按钮"能退出，而按钮就在
  这层下面
- **修法**：outside-mousedown 关、Esc 关、`set_view` 时清
- **规模**：小

### ☑ B2. 设置面板不吃键盘焦点 ✅ **已修**

`settings_panel.rs` 里 `track_focus` 和 `FocusHandle` 出现**各 0 次**。
文档保留焦点（`mod.rs:2672`）。

- **现象**：Ctrl+, 打开设置后——方向键移动的是**正文光标**、Tab 让**正文**缩进、
  打字改的是背后那篇正文
- **修法**：给面板加 FocusHandle + 把按键路由过去
- **规模**：中

### ☑ B3. 阅读模式能插入表格 ✅ **已修**

`format_bar.rs:259` 的 `insert_table` 没有 `is_editable` 门槛；而
`Document::read_only` 只管标记可见性（`doc/lib.rs:663`、`:680`），
**不拦编辑**——所有编辑拦截都在 app 层的 `is_editable()`。

- **现象**：Edit 模式打开表格网格 → Ctrl+3 切到阅读 → 网格还在 → 点格子照样插表
- **修法**：`insert_table` 前判 `is_editable()`；`set_view` 时清 `table_grid_open`
- **规模**：小（与 B1 同一处代码）

### ☑ B4. 链接浮层吞键但不吞剪贴板 ✅ **已修**

`keys.rs:38-61` 在 `link_popup` 打开时捕获所有非 Ctrl 键，但 `Ctrl+V`
落到 `do_paste`（`clipboard.rs:41`，没有 popup guard）→ URL 被粘进正文；
`Ctrl+A` 则选中整篇。

- 另外：点击正文会移动光标（`mod.rs:2712`）但不关浮层，浮层继续吃后续按键
- **修法**：加 popup guard；点击正文时关闭
- **规模**：小

### ☑ B5. 表格列宽每次编辑被清 ✅ **已修**

`mod.rs:1514` 的 `self.table_cols.clear()`，注释理由是"源码修改会生成新的
BlockId；旧表格列宽既不会再命中"。**这个理由不成立**——BlockId 是内容寻址的，
改文档**别处**的文字不会改变这张表的 BlockId，旧条目照样命中。

- **现象**：拖完列宽、打一个字 → 列宽弹回自适应；重开文件也不保留
- **修法**：删掉这行；改成按"BlockId 已消失"淘汰 + 上限
- **规模**：小（但持久化是另一个更大的话题）

---

## P1 · 性能：每次按键都在付钱（1 条主项）

### ☑ P1. `measured_heights` 把「总高」当「单行高」比较 ✅ **已修**

链路（已逐跳核实）：

```
doc_view.rs:495-510   对**每一个**可见行上报 (line, visual_lines, height)
                      其中 height = visual_lines × glyph_line      ← 总高
doc_view.rs:779       → doc.set_line_metrics_batch(&wrap_report)
doc/lib.rs:1388       base = metrics.line_height                     ← 单视觉行高
doc/lib.rs:1396       if height > base + 0.01 { 写入 measured_heights }
```

折行行 `height ≥ 2 × glyph_line ≥ 2 × base`，所以**只要有任意一行折行就必然写入**。

后果在 `rebuild`（`doc/lib.rs:1215-1225`）：`measured_heights.is_empty()` 这条
快路径永远走不到，于是每个按键都要建那份 15000 项 HashMap——而
`doc/lib.rs:1211` 的注释自己写着「实测约 1.2ms，比排版本身贵一个数量级」。
同一开关还连带两趟 15000 次遍历（`1249-1260` 过继循环、`526-541` reindex 迁移）。

`incremental_bench` 不画界面，所以永远走空路径——**公布的 455–668µs 是
空地图路径的数字**。

**已做的修复**：判据从 `height > base` 改成 `height > base × 视觉行数`
（预期总高）。默认参数下 `glyph_line` 恰好等于 `base`（`16 × 1.75 = 28`
对 `16 × 1.0 + 4 = 20`），所以普通折行行不再写入。

**护栏（两道，都已反向验证能抓住回归）**：
- `antheia-doc` 单测 `wrap_height_tests::a_wrapped_line_is_not_a_measured_height`
- `antheia-app` 冒烟测试 `perf_guard_smoke::drawing_a_wrapped_document_records_no_measured_heights`
  —— **真的渲染一帧**再断言，因为 bench 不画界面根本测不到这条
- 新增实时探针 `Document::measured_height_lines()`（`Stats` 是 rebuild 快照，
  而行高回报发生在 rebuild **之后**，用它做断言会天然滞后 —— 这个坑踩过一次）

**仍然存在**：被行内公式/图片**真的**撑高的行还是会记录（那是
`measured_heights` 的本意），所以含行内对象的文档在那几行可见时仍会走非空
路径。要彻底消除，得把 `old_spans` 那份 HashMap 换成按 `line_start` 的
**双指针归并**（两个 units 列表本来有序，`partition_point` 在 `:1393` 就是
这么用的）——O(n)、零哈希、零分配。

### ☑ P1b. 彻底去掉 `old_spans` 的哈希 ✅ **已修**

只有当真被撑高的行存在时才需要过继。可以按
`line_start/line_count → BlockId` 做有序归并，把 15000 项 HashMap 换掉。
规模：中。

### 其它性能项

- ☑ **表格列宽缓存每编辑清空**（同 B5）✅ **已修**
- ☑ **表格列宽持久化**（F-05）✅ **已修**：按文档路径存 `table-widths.json`，
  键是表格 `BlockId`；重开文件、换主题/字号都保留
- ☑ **折行上报的稳态空转**（PERF-08）✅ **已修**：`set_line_metrics_batch`
  加等价快路径，100 行 1,989→264ns、200 行 3,991→512ns（7.5×）
- ☑ **前缀和随文档长度增长**（PERF-07）✅ **已实测，结论不改**：
  2k→100k 行稳定 2ns/行，100k 行最坏 109µs = 帧预算 0.68%；
  换 Fenwick 会破坏 `visible_range` 的二分，净负。曲线见 `docs/PERF.md`
- ☑ **缓存口径不统一**（PERF-09）✅ **已修**：`cache_stats::CacheStats`
  接入 shape/syntax/math/media，开发者角标第四行显示命中率与驻留
- ☑ **有序列表编号每帧重新 shape** ✅ **已修**：`paint_small_text`
  按 (文本, 字号, 主题代, 字体代) 缓存 shape 结果（模式同 `gutter_number`），
  命中后每帧只剩 paint
- ☑ **语法 reconcile 每次重哈希全部代码文本** ✅ **已修**：
  `BlockKind::CodeBlock` 在**解析时**算一次 64 位内容哈希（`chash`，
  增量解析复用块即复用哈希），`CodeKey` 手写 Hash/Eq 只碰这个 u64，
  判等先指针相等再内容兜底。100KB 代码每按键的重哈希归零
- ☑ **`ShapeCache` 用 `Vec::remove(0)` 淘汰** ✅ **已修**：`order` 换
  `VecDeque`，淘汰走 `pop_front`；后续 PERF-06 又换成真 LRU
- ☑ **`PaintedRow` 每帧深拷贝 `LinePlan`** ✅ **已实测，结论不改**
  （2026-10-30）：`examples/lineplan_clone_bench.rs` —— 一屏 100 行
  深拷贝 **4.7µs/帧** = 帧预算 **0.03%**（对照：shaping 一帧 1–3ms）。
  「存行号、按需读 layout」要触及 30+ 调用点，纯亏。与 PERF-07 同判
- ☑ **端到端采集缺口** ✅ **已修**（Debug 模式三件：角标扩容含
  `measured` 探针、debug.log 带时间戳落盘；真机数字待补进 PERF.md）

---

## P1 · 每天都在误伤（4 条）

### ☑ U1. 阅读模式键盘几乎全废 ✅ **已修**

`keys.rs:230`：`if !self.is_editable() || !self.focus.is_focused(window) { return false; }`
注释说"其它按键一律不处理，交给浏览器式的滚动等默认行为"——**原生窗口没有这个
机制**，gpui 的 Windows 后端也不处理 PageUp/Down。

- **现象**：阅读模式下 PageDown/Space 不能翻页、方向键不能滚、`Ctrl+A` 不能全选
  （于是没法整篇复制）。只能靠鼠标滚轮
- **修法**：把滚动键、全选、视图级快捷键（主题/侧栏/缩放）提到 `is_editable` 门禁之前
- **规模**：中

### ☑ U2. 大纲滚不动 ✅ **已修**

`sidebar.rs:47-52` 每次 render 都无条件
`self.sidebar_scroll.scroll_to_item(p, ScrollStrategy::Top)`。光标闪烁本身每秒
重绘约 10 次，所以用滚轮把大纲往下拨，下一帧就被拉回当前节。

- **修法**：只在 `active_outline` **变化**时滚，且只在目标不在视野内时滚
- **规模**：小

### ☑ U3. 错误反馈几乎全是错的 ✅ **已修**

17 处写 `save_error`，但 `chrome.rs:600-607` 对**任何** `save_error` 都渲染
硬编码的「保存失败 —— 点击重试」并丢弃原因文本；只有保存失败那一处另外弹了
toast（`files.rs:696`）。

- **现象**：截图成功（`command_palette.rs:671` 写的是"截图已保存…"）→ 标题栏显示
  红点 + "保存失败"；图片粘贴无路径、打开/导出/重命名/删除失败 → 全部不可见
- **修法**：每个 `save_error` 写入点都弹 Error toast（不自动消失）；
  导出/截图成功弹 Success toast
- **规模**：小–中

### ☑ U4. 命令面板的快捷键提示是错的 ✅ **已修**

`command_palette.rs:106-107`：Split 提示写「Ctrl+3 后循环」、Read 写「Ctrl+E 循环」。
实际 `keys.rs:213-215`：Ctrl+3 直接是 Read；Ctrl+E 只在 Edit↔Source 之间循环。

- **修法**：改提示文字；给 Split 一个直接键位（目前没有）
- **规模**：小

---

## P2 · 结构性缺口

### ☑ S1. 链接点不动 ✅ **已修**

`mod.rs:730` 的字段注释写着「Ctrl+点击链接、或在链接上按 Enter 打开」，
但 `handle_click`（`mod.rs:1908`）**没有 link 分支，签名里也拿不到 Ctrl 修饰键**
（调用点 `mod.rs:2717`），`Cargo.toml` 里没有任何打开 URL 的依赖。

- **现象**：`[x](other.md)`、`[x](https://…)`、`#锚点` 全是死的
- **修法**：把 modifiers 传进 `handle_click`；Ctrl+click 时外部 URL 用 opener 打开、
  站内 `.md` 相对路径切文档、`#anchor` 滚到标题
- **规模**：中

### ☑ S2. 从选区创建链接 / 插入图片没有入口 ✅ **已修**

格式栏 16 个按钮全是文字/标题/列表标记（`format_bar.rs:87`），命令面板 26 条
没有插入类命令。唯一的链接 UI 是 Ctrl+Shift+K 编辑**已有**链接，光标不在链接上
时静默无反应。图片只能粘贴或拖拽。

- **规模**：中

### ☑ S3. 侧栏键盘不可达 ✅ **已修**

全 App 只有 2 个 `FocusHandle`：`Editor`（`mod.rs:675`）和 `TextField`
（`text_field.rs:28`）。侧栏没有。`theme.focus_ring` 定义了但全项目未使用。

- **现象**：文件列表 / 大纲 / 搜索结果 / 项目搜索全部鼠标专用；
  Ctrl+\ 只切可见性、不移焦点，而且它在 `keys.rs:230` 的门禁之后
- **修法**：加 `sidebar_focus` + 每 tab 选中下标，容器 `track_focus()`
  + `on_key_down`（↑↓ 移动、Enter 执行、Esc 还焦点），画焦点环
- **规模**：中

### ☑ S4. Split 双栏联动 ✅ **已修**

契约：**两栏视口顶部对齐同一条物理行**。右栏（主视图）动，左栏跟；
用户滚左栏，右栏跟过去；点左栏某行，右栏光标跳到该行行首。左栏补了
行号与「右栏光标所在行」的淡底色高亮。防死循环守卫见
`scroll.rs::sync_split_scroll` 的注释（谁偏离记录值谁是被用户动的）。

两个实现要点（都写在源码注释里）：
- `logical_scroll_top()` 对 uniform_list 返回的是「上帧可见子项下标」，
  不是行号 —— 行号要用「滚动偏移 ÷ 行高」换算（行等高）；
- uniform_list 的**行** hitbox 不参与 mouse_down 命中（列表自身的
  hitbox 参与）—— 点击处理挂在列表层，行号由列表顶 + 偏移推出。
- （附带项 Ctrl+4 直达分栏已随 U4 完成）

### ☑ S5. 多标签页 ✅ **已修**

`Editor` 持有一个 `Document` + 一个 `path`；根视图就是 `Editor`
（`main.rs:148`/`198`）。Ctrl+N 是"替换当前文档"、Ctrl+W 是"关窗口"。

- **修法**：引入 `Workspace` 作为新根视图，持 `Vec<Entity<Editor>>` + active 下标，
  标题栏下加标签条。`Editor` 已是自包含实体，第一版可以每 tab 一个
- **规模**：大（2–3 天）

### ☑ S6. 文件夹树 + 递归搜索 ✅ **已修**

`list_markdown_files` 跳过目录（`io/src/lib.rs:378`）；侧栏只列同目录平铺文件；
项目搜索只扫当前文档父目录；Ctrl+P 只搜最近文件 + 同目录；没有"打开文件夹"命令。

- **规模**：大（3 天+）

---

## P3 · 小而值（2026-11-04：全部收口）

> 上一版列了 13 条，其中 4 条写的时候就已经修过了（窗口几何 / 阅读位置 /
> 键盘切换写设置 / 带标题链接 —— 标记过时）；其余 8 条本轮全部收口。

- ☑ **窗口几何不记忆** ✅ 已修（`settings.window` + `save_window_geometry`）
- ☑ **纯阅读位置丢失** ✅ 已修（`touch_recent`：切标签 / 关窗都落盘，只读不写）
- ☑ **键盘切换不写 settings** ✅ 已修（`toggle_theme` 持久化目标外观）
- ☑ **带标题的链接编辑被破坏** ✅ 已修（`split_draft_url_title` 拆 url 与 title）
- ☑ **表格工具 tooltip 被裁** ✅ 已修（2026-10-31）：格式栏 `overflow_hidden`
  会把行内气泡整条裁掉，13 个表格按钮的提示一个都看不见。切到顶层
  浮层机制（`tip_watcher_with` → `render_tip_overlay`），与主按钮同款
- ☑ **项目搜索输入框浅色黑底白字** ✅ 已修（每帧把主题色写进 TextField）
- ☑ **callout 硬编码 10 个 RGB** ✅ 已修（2026-10-31）：`callout_colors`
  改读主题令牌 `CalloutColors { bg, bar, fg }`；附带修好「主题切换动画
  期间提示块不变色」（硬编码值不参与逐帧插值）
- ☑ **浅色主题对比度** ✅ 已修（2026-10-31）：AA 断言从「只跑暗色」
  扩到两套主题，顺带抓出三个浅色看不清的值 —— text_faint 2.82→4.93、
  列表圆点 1.48→4.55、滚动条 2.19→3.07
- ☑ **Info toast 覆盖 Error toast** ✅ 已修（Error 期间到达的 Info 排队）
- ☑ **格式栏 <850px 按钮被裁** ✅ 已修（2026-10-31）：两行制 ——
  装不下自动换行，高度估算与 `content_top_y` 同一方法（`format_bar_height`），
  「删除表格」在窄窗口够得着了
- ☑ **没有最大化/还原按钮** ✅ 已修（2026-10-31）：标题栏补上，
  `zoom_window` 切换，图标随窗口状态切（□ / ❐）；应用菜单仍不做
- ☑ **富文本粘贴 Windows 不可达** ✅ 已修（2026-10-31）：app 层直读
  CF_HTML（"HTML Format" 注册格式，gpui 后端只读 CF_UNICODETEXT），
  片段偏移解析 + StartFragment 注释剥离。两道门槛防误伤：
  有**富文本结构**（p/h/b/ul/table/a…）才转 —— VS Code 复制代码的
  span 壳不转，粘代码一个字节不动；表格来源不在这转（TSV 路径更好）
- ☑ **CRLF** ✅ **已修**（2026-11-04）：`antheia-io` 新增 `Eol`，读入时
  归一化为 LF、行尾约定与编码一起返回；`Editor` / `Tab` 记住行尾，保存时
  **只在写盘字节上**还原（LF 走 `Cow` 借用，不全文复制）。回传给外部合并
  base 快照 / 崩溃恢复的文本保持 LF，不会被判成全文冲突。剪贴板粘贴本来
  就会归一化（`editor/clipboard.rs`），所以内存里永远只有 `\n`，排版层、
  IME、查找替换、三路合并都不必再防 `\r`。字节级往返、编码 × 行尾组合
  与真实文件读入归一化都有测试守着。

---

## P2 · Debug 模式（评估，2026-10-24）

### 现状：一半已经有了，缺的是「入口」和「覆盖面」

| 设施 | 位置 | 触发方式 | 内容 |
|---|---|---|---|
| `Perf` 结构 | `editor/mod.rs:531` | — | 9 个字段 |
| 屏幕角标 | `chrome.rs:686` `render_perf` | `show_perf` | 一行 5 个数字 |
| 后端日志 | `doc_view.rs:791` | `ANTHEIA_PERF=1` | 11 字段，逐帧机器可读 |
| 几何转储 | `doc_view.rs:648` | `ANTHEIA_DUMP_GEOM` | 行框几何 |

`show_perf` 只由环境变量 `ANTHEIA_PERF` 决定（`mod.rs:1101`），
**界面上没有任何开关**。所以现在想看一眼性能数字，得关掉程序、
设环境变量、再启动。这才是真正的缺口。

### 建议做的（按性价比排）

1. **☑ 设置面板「显示 → 性能角标」+ `settings.debug`** ✅ **已修**
   开关即开即灭并持久化；`show_perf = debug || ANTHEIA_PERF`。

2. **☑ 角标扩容** ✅ **已修**
   三行：帧概览（原有）+ 分段耗时（parse/plan/reindex µs）+ 探针
   （`measured_height_lines` / `revision` / 撤销深度 / 窗口槽位）。

3. **☑ 后端日志落盘** ✅ **已修**
   开发者开关开着时逐帧 PERF 行写 `<数据目录>/debug.log`，带 `t=`
   时间戳与 `win=` 窗口标识；超 8MiB 从头开始。`ANTHEIA_PERF=1`
   （bench.sh）仍只进 stderr —— 两条通路刻意分开，跑基准不碰磁盘。

### 明确不建议

- ✗ **做一个完整的调试面板/检查器**（像 Chrome DevTools）。这个编辑器的
  可变量就那么多，角标 + 日志已经够；面板的维护成本远大于收益
- ✗ **在 debug 模式里画行框/基线/命中区域**（`ANTHEIA_DUMP_GEOM` 已经有
  数据了）。只在排查具体布局 bug 时临时加，不要常态化 —— 它会让
  「这一帧为什么慢」多出一个只在 debug 下存在的绘制分支
- ✗ **debug 模式走进 release 默认路径**。所有探针必须挂在开关后面，
  开关为 false 时连统计都别做（`show_perf` 目前就是这么设计的）

---


## 明确不做

- ✗ **`LinePlan` 内存优化**：248B × 20000 = 4.7MiB，但每行还有堆上的
  text/runs，实际约 8–9MiB。现实 5000 行只省 2MiB 左右，用户不可见，
  却要动整个排版层
- ✗ **Fenwick 树换前缀和**：5000 行下每次按键省 20–50µs，不值得
- ✗ **更多 Markdown 语法**：`BlockKind` 13 种 + `InlineStyle` 10 种已覆盖
  GFM / Typora / Obsidian 主流

---

## 执行顺序

> 状态以本节为准（2026-10-24 晚核实过源码）。只有第 0 项真的做完了。

```
第一批（半天内，全是数据安全，风险低）
  ☑ 0. P1 measured_heights 判断错误                     已修 cf3a477
  ☑ 1. B1 表格选择器退出路径 + B3 阅读模式拦截          已修（Esc / 点外部 / 阅读模式双向拦截）
  ☑ 2. B2 设置面板吃按键                                已修（面板开着时除 Esc、Ctrl+, 外全吞）
  ☑ 3. A1 项目搜索跳转走脏检查                          已修（改走 request_file_action）
  ☑ 4. A2 外部修改保存前比对                            已修（save 前比对 mtime + 横幅两个出路）
  ☑ 5. A4 重命名点击正文取消                            已修（点正文 cancel_rename）
  ☑ 6. U2 大纲只在 active 变化时滚动                    已修（last_outline_scroll）
  ☑ 7. U3 错误反馈全部走 toast                          已修（截图成功不再伪装成保存失败）
  ☑ 8. B4 链接浮层吞剪贴板                       已修（复制/切割不动正文，粘贴进草稿）
  ☑ 9. B5 表格列宽被清                          已修（按活着的 BlockId 淘汰 + 上限）
  ☑ 10. A3 崩溃恢复单槽位                       已修（recovery-<slot>.json + 恢复列表 F-03）
  ☑ 11. S1 链接点不动                            已修（Ctrl+点击 ShellExecuteW）
  ☑ 12. S2 选区建链接 / 插图没入口              已修（Ctrl+Shift+L / Ctrl+Shift+I）
  ☑ 13. U1 阅读模式键盘全废                     已修（导航/选择放行 + 新增翻页）
  ☑ 14. U4 命令面板提示错                     已修（Ctrl+4 分栏，提示全对）
  ☑ 15. S3 侧栏键盘不可达                       已修（sidebar_focus + ↑↓/Enter/Esc）
  ☑ 16. P1b old_spans 哈希                     已修（HashMap → 有序 Vec + 二分）
  ☑ 17. S6 文件夹树 + 递归搜索                已修（打开文件夹 / 树形侧栏 / 递归搜索）
  ☑ 18. S5 多标签页                          已修（标签条 / Ctrl+T,W,Tab）

性能批（P0 全部完成，P1 全部完成）
  ☑ PERF-01 基准脚本 schema 校验                已修
  ☑ PERF-02 输入→呈现延迟测量                   已修
  ☑ PERF-03 8MiB 以上轻量编辑凭证               已修
  ☑ PERF-04 导出快照 ExportSnapshot            已修 + A4 实测
  ☑ PERF-05 代码块源码快照复用                  已修
  ☑ PERF-06 ShapeCache 真 LRU                 已修
  ☑ PERF-07 前缀和缩放                          已实测，结论不改（2ns/行，100k 行 109µs）
  ☑ PERF-08 折行上报稳态空转                    已修（7.5×，2.0µs → 0.3µs/帧）
  ☑ PERF-09 统一 CacheStats + 角标汇总          已修

剩下的（2026-11-04 复核）

  ☑ F-04 / F-06 / F-07 / F-08 / F-09 / F-10 全部已修 —— 详见
    `docs/ARCHITECTURE_ROADMAP.md` §4 与提交 `fc3ce6e`、`581f7b2`
  ☑ PaintedRow 每帧深拷贝 LinePlan —— 实测 4.7µs/帧（帧预算 0.03%），
    **决定不改**，见 `examples/lineplan_clone_bench.rs`
  ☐ 剩下的都在发行轨道，见 `docs/RELEASE.md`：自动更新检查（v1）、
    正式图标替换、Windows 真机滚动帧率、M4 稳定性验收、首次发版

**原则**：第一批全是"用户踩一次就再也不信任这个编辑器"的问题——丢数据、
卡死、误改。它们比加功能优先。

**本批 0–18 项与 PERF-01..09 现已全部完成**（2026-11-04 复核）。
后续投入以发行轨道为准，见 `docs/RELEASE.md`。
