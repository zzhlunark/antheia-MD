# 架构与维护

| 路径 | 职责 |
|---|---|
| `crates/antheia-markdown` | 解析 Markdown，生成带源码区间的 AST。`lib.rs` 是 AST 类型；`parse`（全量入口）、`incremental`（脏块增量解析）、`builder/`（事件流 → 块：`mod` 骨架、`events` 叶子事件、`tags` 容器标签）、`helpers`（目录 / 高亮 / 脚注等辅助） |
| `crates/antheia-layout` | 从源码和 AST 生成排版单元，维护标记与文本的偏移映射。`lib.rs` 是行计划数据类型；`params`、`line_plan`（坐标映射）、`caret`（marker 显示模式）、`block_id`（内容寻址 id）、`document`（全量入口与 `UnitPlan`）、`incremental`、`relayout`、`leaves`、`physical_line`、`table`（表格行）、`runs`（行内 run 构建） |
| `crates/antheia-doc` | 持有 Rope、选区、撤销栈与行几何。`lib.rs` 是 `Document` 与选区；`undo`、`build`、`query`、`edit`、`rebuild`、`heights`、`row_box`；`editing/`（导航、批量替换、块级命令）；`table/` 定义表格编辑边界（`mod` 定位查询、`grid` 网格读写与结构编辑、`ops` 表格命令）；`search` |
| `crates/antheia-io` | 编码与行尾、原子写、文件与目录操作：`decode`、`write`、`files`、`watch` |
| `crates/antheia-theme` / `antheia-math` | 主题颜色与排版参数（`color`、`user_override`、`blend`、`palettes`、`motion`）/ 公式排版 |
| `crates/antheia-app/src/editor` | 编辑器状态、文件与标签、输入、侧栏和工具栏。`mod.rs` 只留子模块声明、小类型与常量；`state`（`Editor` 结构体）、`construct`（构造）、`painted`（上一帧行几何）、`status`（Toast / Perf）、`blink`、`edit_flow` / `edit_ops`（编辑后调度与基本编辑）、`hit_test`、`callout_fold`、`typing`、`welcome`；`render`（每帧状态同步与根布局）、`render_chrome`（根节点兜底事件、外部修改横幅）、`content_pane`（正文区事件与内容）；`files/`（`dialogs`、`rename`、`open`、`save`、`export_recovery`、`workspace`）；`sidebar/`（`mod` 组装、`chrome` 路径条与分段、`rows` 行构件、`actions` 交互）；`keys/`（`mod` 的 `handle_key` 守卫链、`global` 全局快捷键、`edit_keys` 正文编辑键、`caret_move` 光标移动）；`overlay/`（`image_hit` 缩放柄 / 勾选框、`image_crop` 裁剪、`link` 链接气泡与跳转）；`tabs/`（`mod` 的 `Tab`、`switching`、`bar`、`open`）；`scroll/`（`mod` 视图锚点、`jump`、`into_view`、`anim`）；`text_input/`（`mod` UTF-16 换算、`handler` 输入法接口）；`table_ops/`（`mod` 列宽拖拽、`cells`、`insert_hint`）；测试在 `editor/tests/` |
| `crates/antheia-app/src/doc_view` | 可见区排版与渲染；绘制结果也供命中、光标和输入法使用。`mod.rs` 是常量、`PaintCtx`、`DocView` 与宽度 / 行号栏换算；`element`（gpui `Element`：布局、命中条、`paint` 总流程）、`frame`（`paint` 各阶段：shaping、表格排版、几何校正、底色 / 选区、媒体与文字、覆盖层）、`probes`（几何转储、光标稳定性、延迟与性能探针）、`shape_cache`、`shaping`、`gutter`、`labels`、`backgrounds`、`runs`、`row_paint`、`table_layout`、`selection`、`media_overlay`、`caret`；测试在 `doc_view/tests/` |
| `crates/antheia-app/src/export` | 后台导出。`html_inline` / `html_blocks` / `html`（HTML）；`pdf_image`、`pdf_builder`、`pdf_items`、`pdf`（入口、组页、页眉页脚）、`pdf_assemble`（对象组装与 xref、纯文本 PDF）；测试在 `export/tests/` |
| `crates/antheia-app/src` 其余目录 | `command_palette/`（`mod` 命令表、`model` 面板状态、`render`、`run`）；`format_bar/`（`bar` 主体、`overflow`、`table_grid`）；`media/`（`mod` 缓存与 `MediaState`、`layout`、`request`、`raster`）；`syntax/`（`mod` 调度与缓存、`highlight` syntect 着色）；`session/`（`mod` 设置与最近文件、`recovery`、`table_widths`）；`word_stats/`（`mod` 口径与计数入口、`scanner`）；`html_paste/`（`mod` 判定、`convert`、`table`）；`smoke/`：无头 UI 冒烟测试（`table_smoke/`、`tabs_smoke/`、`marker_smoke/` 按主题分文件，共用夹具在各自 `mod.rs`） |
| `crates/antheia-app/src/icons` | SVG 图标与控件提示 |
| `vendor/gpui` | GPUI 及[本地补丁](../vendor/gpui/PATCH.md) |
| `scripts` / `docs/fixtures` | 构建、验收工具与 Markdown 样本 |

下层 crate 的单元测试放在各自的 `src/tests/`，按主题分文件；源文件以不超过 500 行为准，超了按职责拆模块（`impl` 可以分散在子模块里），公开 API 一律由 `lib.rs` 重新导出。应用层同理：大模块是目录（`mod.rs` + 按职责的子模块，子模块以 `pub(crate) use` 重新导出），过长的函数把阶段原样提成同一类型上的辅助方法，测试放在模块目录下的 `tests/`。

## 数据与几何

- Rope 是正文的唯一事实；选区与 AST 均使用 UTF-8 字节偏移。只在输入法接口转换 UTF-16，只在文件读写边界还原编码与行尾。
- `row_boxes()` 给出可见行与几何位置。正文、单元格、光标、选区和候选窗定位使用同一帧的排版结果。滚动句柄存负的平移量，文档层读非负滚动距离。
- 增量解析与排版只复用可以验证的区间；不能证明可复用时重算。异步任务交付前核对对应文档代次，切换文档后不能应用旧结果。
- 保存使用外部修改检查和原子写。文件管理经 `editor/files/` 维护路径、标签、最近记录、列宽存档及恢复状态。

## 交互约束

- 表格在编辑视图不暴露竖线或分隔行。同格选区按字高亮，跨格按矩形高亮，跨出表格回到普通选区。清空矩形选区只改格内容，表格结构编辑走独立命令。列宽与横滚属于视图状态，不写入 Markdown。
- 表格动作的键位、名称只在 `editor/table_menu.rs` 定义一次，键盘、右键菜单、浮动工具条与命令面板共用。右键菜单是通用组件 `context_menu.rs`（条目 = 名称 + 快捷键 + 动作闭包），其它区域可直接复用。
- 编辑视图保留表格后的必要空行，防止普通段落变成数据行。源码视图与分栏左侧允许直接改 Markdown；分栏右侧不接管编辑光标或滚动位置。
- 媒体加载与源码露出不应让文档闪烁或抢焦点。沿用现有视口锚定，不在控件绘制中再推导一套正文几何。
- 标题栏的拖拽区与按钮不重叠。格式栏固定一行，超出宽度的动作收入省略号。浮动表格工具条不占正文高度。提示气泡按控件边界定位，Windows 使用不激活的原生浮窗，可越过应用窗口边界。

开发约定与离线验收命令见 [`AGENTS.md`](../AGENTS.md)。旧路线图与实施记录仍可在 Git 历史中查阅。
