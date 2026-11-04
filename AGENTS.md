# AGENTS.md — Antheia-MD 工作约定

> 只写「动手前必须知道的原则」和「改完怎么验」。细节在 `docs/`。
> **待办状态以 `docs/BACKLOG.md` 为准**；`ROADMAP.md`、
> `ARCHITECTURE_ROADMAP.md` 含实施前的历史快照，别照着「未实现」重做。
> 加新功能前读 `docs/CONVENTIONS.md`，背景读 `docs/PLAN.md`。

## 0. 这是什么

Rust 2024 + GPUI 的 **WYSIWYG Markdown 编辑器**：屏幕上看到排版结果，
存盘 / 复制的始终是可编辑的 Markdown 源码。单进程自绘，无 WebView、无 Electron。
发行主线是 **Windows 单文件 exe + Inno Setup**，跨平台搁置（`docs/RELEASE.md`）。

```
antheia-app → antheia-doc → antheia-layout → antheia-markdown
            ├ antheia-io        （编码 / 行尾 / 原子写 / 目录列举）
            ├ antheia-theme     （双主题 + 对比度）
            └ antheia-math      （公式排版）
```

## 1. 唯一事实来源

违反这几条，症状都是「不崩、只是系统性偏一点」，最难查。

1. **Source Rope 是文本唯一事实**。AST / Layout / shape / 媒体位置都是可重建的派生结果。
2. **`antheia_doc::row_boxes()` 是屏幕几何唯一事实**。绘制、光标、选区、命中测试、
   IME 候选框定位全部读同一份 `RowBox`，不另造第二套坐标算法。一次 shaping
   同时供「画字形 / 光标 x / 选区矩形 / 命中测试」，结构上不可能不一致。
3. **全文坐标只有 UTF-8 字节偏移**；`Selection` 是源码字节区间，不是屏幕行列。
   只有 `EntityInputHandler` 的 IME 边界转 UTF-16。
   - 例外各自成立，不要"统一"：搜索结果的 `col` 是**字符**下标（要切 `String`）；
     跨文件跳转只传**行号**（偏移是文档实例的属性，行号才是文件的属性）。
4. **内存里永远只有 LF**。编码与行尾只在 `antheia-io` 读写盘边界转换；
   `Editor` / `Tab` 记住 `encoding` + `eol`，保存时只在写盘字节上还原行尾。
   剪贴板粘贴入口已归一化，别在排版层防 `\r`。
5. **revision / document_epoch 是派生结果代次**。异步结果必须校验代次；
   切标签、关文档后旧任务不得回写新文档。gpui 的 `Task` 被 drop 就取消，
   只有 `detach()` 才继续跑。

## 2. 分层边界

- **`gpui` 只允许出现在 `antheia-app`**；文件 IO 只在 `antheia-io`。
  下层 crate 不感知窗口、焦点、Task、文件对话框 —— 它们必须能纯内存单测。
- `scripts/check-boundaries.sh` 守着这两条，改依赖前 / 验收时都要跑。
- app 负责调度与生命周期；缓存只优化、不改变语义（清空后与 warm 结果一致）。

## 3. 不变量（改动后必须仍成立）

- **三条路径等价**：全量布局、编辑增量、光标移动增量逐字段一致。
  增量解析只在能严格证明自足时走，否则全量 —— 正确性优先于命中率。
- **绘制顺序**：`块底色 → 选区 → 文字 → 光标`。代码块底色不透明，
  光标排在它后面就会被盖掉。
- **滚动偏移是平移量**：`ScrollHandle::offset()` 是 `[-max, 0]`，越负越往下。
  符号转换收敛在 `doc_view::scroll_distance()`，有单测钉着。
- **两段式几何**：折行数只有 app 排完字才知道，文档层在编辑当下只能近似。
  任何依赖最终几何的滚动 / 动画都必须等上报之后（`scroll_follow_pending`）。
- 结构编辑的 wrap 数迁移守恒；撤销 / 重做精确恢复源码与选区。
- 表格命中用**窗口坐标**，进 `cell_at` 前不做二次原点转换。
- 源标记：块首按**行**、行内按**片段**；`unit_id` 的光标分量用片段序号，
  不放裸字节偏移（否则实测行高每次按键都丢，打字会上下晃）。
- **顺序是语义的一部分**：例如项目搜索跳转必须排在「阅读位置记忆」之后，
  否则装完文档就被光标复位覆盖。这类地方注释要写清为什么。

## 4. 写代码的方式

- **不做防御性编程**：不加多余 guard / 兜底 / 重复校验；靠既有契约保证正确性，
  改动最小、直击根因。**不加过量测试** —— 只在数据安全、共享坐标、
  增量等价、已发生回归处留测试，不为每一行机械补测试。
- **没量过的数字不许写进结论，没按过的键不许写进「已完成」**（`PLAN.md` §七）。
  优化要有同机前后对比；只改善微基准而完整帧不变，就保留更简单的实现。
- **数据安全优先于功能**：脏检查、外部 stamp 比对、原子写（写盘失败保留原文件）、
  崩溃恢复槽位，任何新入口都不许绕过。
- **动效不许为性能砍掉**：让它自己变便宜（播完停帧、只重算目标），
  而不是删掉；动效只改绘制坐标，不改文档几何。
- 图标统一 Lucide 单色 SVG（跟随文字色），不用 emoji / 字形占位。
- 删掉「每帧都在变」的机制时，检查依赖这个前提的下游；
  改动「兜底覆盖」逻辑时，预期会露出被它压住的真 bug。
- 改「渲染内容」时，把依赖像素宽度的测试一并复查（阈值常是巧合）。

## 5. 验收顺序

```bash
cargo check --workspace --offline --all-targets
cargo test --workspace --offline
bash scripts/check-boundaries.sh
cargo build -p antheia-app --release --offline      # fat LTO，全量链接约 8 分钟
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Blocks
```

- 交互式 smoke 需要**前台桌面会话**；无头 / 工具会话会在脚本自己的焦点防护处停下。
- 改 PDF 生成代码后用外部阅读器验一次（`pdfinfo` / `pdfimages -list` / `pdftotext`）：
  xref 指错位置时单测全绿、宽容的阅读器也能打开。
- 改标记 / 几何跑 `incremental_bench` 与 `wrap_height_tests`；
  性能基线口径见 `docs/PERF.md`。

## 6. 踩过的坑（别再踩）

- ropey 的 `Rope::slice()` 收**字符**下标，`byte_slice()` 才是字节。
  写错时 ASCII 恰好正确，一遇中文就 panic —— 而且崩在 IME 回调里。
- `[profile.release] debug-assertions = true` **是故意的**：没有 Windows SDK，
  必须让 gpui 跳过 `fxc.exe`，改为运行时用 D3DCompile 编译内嵌 HLSL。别删。
- `panic = "abort"` 不做：`inline_math` / `media.rs` 的 `catch_unwind` 是
  「渲染崩溃回退文本」的兜底，abort 会把回退变成整个进程崩掉。
- `image` 只开实际会遇到的格式（avif 会拖进 rav1e 这个用不上的 AV1 编码器）；
  `vendor/gpui` 的补丁必须留在版本库里（全局 gitignore 排除 `vendor/`，
  项目 `.gitignore` 靠 `!vendor/` 纳管）。
- 表格列宽按文档路径持久化、键是内容寻址的 `BlockId`；
  换主题 / 字号 / 在别处打字都不能让它弹回自适应。

## 7. 明确不做

跨平台（用户定调搁置）、Fenwick 树换前缀和、`LinePlan` 内存优化、
`PaintedRow` 深拷贝改造（实测 4.7µs/帧，结论是**不改**）、更多 Markdown 语法、
完整调试面板 / 检查器、插件系统与协作 CRDT。
理由与数字见 `docs/BACKLOG.md`「明确不做」、`docs/PERF.md`。

发版走 `docs/RELEASE.md` 的门禁清单；**不擅自发版、打 tag 或上传 GitHub**。
