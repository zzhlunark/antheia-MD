# cpui 本地补丁

来源：https://github.com/DEEIX-AI/cpui ，提交 f4a1586（2026-12-04，0.1.3），Apache-2.0，LICENSE 与 NOTICE 原样保留。
只拷了 `cpui`、`cpui-render`、`cpui-icons` 三个 crate；Cargo.toml 里的 workspace 继承展开成了具体版本。

改动（都标了 `antheia patch`）：

- `cpui/src/input.rs`、`cpui/src/app/view.rs`：`Input` 加中键按下/松开/按住、右键松开、滚轮是否按行（区分鼠标滚轮与触控板）、Alt、Ctrl。
- `cpui-render/src/renderer.rs`：`FontSystem::advance`、`FontSystem::ink`，排版在帧外也能测字。
- `cpui-render/src/draw/frame.rs`：`Frame::glyph`，按给定笔位画单个字，不再整形（编辑器自己逐字落位，几何与绘制同源）。
- `cpui/src/context.rs`、`cpui/src/ui.rs`：`Ui::set_fonts`，换字体不用重启。
- `cpui/src/lib.rs`：`cpui::clipboard`，帧外读写剪贴板文字。
- `cpui/src/ui.rs`：`Ui::repaint_after`，按间隔重画（光标呼吸不必每帧画）。
- `cpui/src/context.rs`、`cpui/src/window.rs`、`cpui/src/app/view.rs`：`Ui::minimize_window`、`toggle_maximize`、`is_maximized`、`window_geometry`（自绘标题栏的窗口按钮与记住窗口位置）。
- `cpui/src/context.rs`、`context/damage.rs`、`ui.rs`：`Ui::custom_scrolled`，自绘区域滚动时整块搬移像素，只画新露出的一条与原地不动的部分（滚动条、光标）。
- `cpui/src/ui/icon.rs`：`Ui::glyph`，不接收指针的图标；`Ui::icon` 本身是控件，放在按钮里会抢走点击。

## r12

- `ui/icon.rs` `Shapes::of`: icons snap to whole logical pixels and use one stroke width
  (`clamp(1.5, 2.0)` logical px) whatever their size, so toolbar icons of 14–16 px match.
