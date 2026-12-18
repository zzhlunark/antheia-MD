# cpui 本地补丁

来源：https://github.com/DEEIX-AI/cpui，标签 v0.3.0（2026-12-12），commit `6987c46fff839ce23111bcb3754d167e0b4d6978`，Apache-2.0，LICENSE 与 NOTICE 原样保留。
同步了 `cpui`、`cpui-render`、`cpui-icons` 三个运行时 crate。Cargo.toml 里的 workspace 继承展开成了具体值，`[lints]` 继承去掉。

改动（都标了 `antheia patch`）：

- `cpui-render/src/renderer.rs`：`FontSystem::advance`、`FontSystem::ink`，排版在帧外也能测字。
- `cpui-render/src/draw/frame.rs`：`Frame::glyph`，按给定笔位画单个字，不再整形（编辑器自己逐字落位，几何与绘制同源）。
- `cpui/src/context.rs`、`cpui/src/ui.rs`：`Ui::set_fonts`，换字体不用重启。
- `cpui/src/lib.rs`、`cpui/src/clipboard.rs`：`cpui::clipboard::{text, set_text}`，帧外读写剪贴板文字（命令不在帧里执行）。
- `cpui/src/app.rs`、`app/runner.rs`、`platform.rs`、`platform/apple/delegate.rs`：`App::open_files` 接收 Finder 的首次与后续文档打开事件，注册发生在应用启动事件之前。
- `cpui/src/context.rs`、`context/damage.rs`、`ui.rs`：`Ui::custom_scrolled`，自绘区域滚动时整块搬移像素，只画新露出的一条与原地不动的部分（滚动条、光标）。上游的整块搬移只认滚动容器。
- `cpui/src/platform/linux.rs`、`cpui/src/clipboard.rs`：`clipboard::html` 读取 Linux/XWayland 的 `text/html` 剪贴板类型，供富文本粘贴沿用现有 HTML 转 Markdown 逻辑。
- `cpui/src/ui/icon.rs`：`Ui::glyph`，不接收指针的图标；`Ui::icon` 本身是控件，放在按钮里会抢走点击。
- `cpui/src/ui/icon.rs` `Shapes::of`：各尺寸图标共用一种线宽（`clamp(1.5, 2.0)` 逻辑像素），14–16 px 的工具栏图标看起来是同一套；落位交给上游的 `IconName::placement`。
- `cpui-icons/src/lib.rs`：`TableColumnRemove`、`TableRowRemove` 两个图标（删除表格列、行）。

cpui 0.3.0 的损伤区域、滚动像素搬移、字体缓存和拖动阈值直接采用上游实现。项目只保留上面这些调用契约和图标差异。

## 已由上游提供、不再打补丁（0.3.0）

- 中键按下 / 松开 / 按住：`Input::middle_pressed`、`middle_released`、`middle_down`。
- 滚轮是否按格：`Input::scroll_notches`。滚轮距离改按系统“每格滚几行”给出，编辑器折算回自己的步长。
- Ctrl：`Input::command`（Windows、Linux 上就是 Ctrl）；Alt、右键松开没有调用者，去掉。
- 按间隔重画：`Ui::request_repaint_after`。
- 窗口按钮与位置：`Ui::minimize_window`、`set_window_maximized`、`window_maximized`、`window_position` + `window_size`。
