# 项目长期约定

- **代码风格（用户 2026-11-04 明确要求）**：不做防御性编程（不加多余 guard / 兜底 / 重复校验），不加过量测试。改动保持最小、直击根因，靠既有契约保证正确性。
- **验收顺序**：`cargo check --workspace --offline --all-targets` → `cargo test --workspace --offline` → `bash scripts/check-boundaries.sh` → `cargo build -p antheia-app --release --offline` → `scripts/native-smoke.ps1`（含 `-Blocks`）。release 用了 fat LTO，全量链接约 8 分钟。
- **事实来源**：待办状态以 `docs/BACKLOG.md` 为准；`docs/ROADMAP.md` 与 `ARCHITECTURE_ROADMAP.md` 含实施前的历史快照，不能当现状。
- **数据契约**：文档内存里永远只有 LF；编码与行尾只在 `antheia-io` 读写盘边界转换，`antheia-app` 的 `Editor`/`Tab` 记住 `encoding` + `eol`。全链路 UTF-8 字节偏移，只有 IME 边界转 UTF-16。
- **发行主线**：Windows 单文件 exe + Inno Setup，跨平台搁置（`docs/RELEASE.md`）。发版前有门禁清单。
- **几何铁律**：`row_boxes()` 是绘制/光标/选区/命中/IME 的唯一几何来源；绘制顺序为块底色 → 选区 → 文字 → 光标。
