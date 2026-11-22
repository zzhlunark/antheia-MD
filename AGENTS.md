# AGENTS.md
这是一个Rust 2024 + GPUI 的 **WYSIWYG Markdown 编辑器**，目录如下：
```
antheia-app → antheia-doc → antheia-layout → antheia-markdown
            ├ antheia-io        （编码 / 行尾 / 原子写 / 目录列举）
            ├ antheia-theme     （双主题 + 对比度）
            └ antheia-math      （公式排版）
```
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

##  写代码的方式
- **不做防御性编程**：不加多余 guard / 兜底 / 重复校验；靠既有契约保证正确性，  改动最小、直击根因。
- **不加过量测试** —— 只在数据安全、共享坐标、  增量等价、已发生回归处留测试，不为每一行机械补测试。
- **数据安全优先于功能**：脏检查、外部 stamp 比对、原子写（写盘失败保留原文件）、
  崩溃恢复槽位，任何新入口都不许绕过。
- **动效不许为性能砍掉**：让它自己变便宜（播完停帧、只重算目标），
  而不是删掉；动效只改绘制坐标，不改文档几何。
- 图标统一 Lucide 单色 SVG（跟随文字色），不用 emoji / 字形占位。
- 删掉任何机制的时候，都应检查相关的功能是否会有丢失
- 改「渲染内容」时，把依赖像素宽度的测试一并复查（阈值常是巧合）。

## 验收顺序
```bash
cargo check --workspace --offline --all-targets
cargo test --workspace --offline
bash scripts/check-boundaries.sh
cargo build -p antheia-app --release --offline      # fat LTO，全量链接约 8 分钟
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/native-smoke.ps1 -Blocks
```

- 改 PDF 生成代码后用外部阅读器验一次（`pdfinfo` / `pdfimages -list` / `pdftotext`）：
  xref 指错位置时单测全绿、宽容的阅读器也能打开。
## 踩过的坑（别再踩）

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
  换主题 / 字号 / 在别处打字都不能让它弹回自适应