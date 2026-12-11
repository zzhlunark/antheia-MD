//! 设计令牌落到 cpui：颜色、圆角、尺寸、动效全部取自 `antheia_theme`，这里不写任何色值。
//! 图标统一走 [`icon`] 这一张表（Lucide 线性图标，与 cpui 的矢量图标同源）。

use antheia_theme::{Rgb, Rgba, Theme};
use cpui::{Color, IconName};

/// 主题里的不透明色。
pub(crate) fn rgb(c: Rgb) -> Color {
    Color::hex((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32)
}

/// 主题里带透明度的颜色。
pub(crate) fn rgba(c: Rgba) -> Color {
    rgb(c.rgb).alpha(c.a as f32 / 255.0)
}

/// 选中项的底色：强调色的淡底（不用左侧竖条）。
pub(crate) fn selected_bg(t: &Theme) -> Color {
    rgb(t.accent).alpha(if t.bg.is_dark() { 0.18 } else { 0.11 })
}

/// 悬停底色。
pub(crate) fn hover(t: &Theme) -> Color {
    rgba(t.hover)
}

/// 由应用主题生成 cpui 主题：控件的颜色、圆角、尺寸都按我们的令牌来。
pub(crate) fn ui_theme(t: &Theme, base_font: f32) -> cpui::Theme {
    let dark = t.bg.is_dark();
    let mut u = if dark { cpui::Theme::dark() } else { cpui::Theme::light() };
    u.background = rgb(t.bg);
    u.foreground = rgb(t.text);
    u.surface = rgb(t.surface);
    u.muted = rgb(t.surface_alt);
    u.muted_foreground = rgb(t.text_muted);
    u.border = rgb(t.border);
    u.border_strong = rgb(t.border_strong);
    u.accent = rgb(t.accent);
    u.accent_hover = rgb(t.accent).mix(rgb(t.text), 0.12);
    u.accent_active = rgb(t.accent).mix(rgb(t.text), 0.22);
    u.accent_foreground = rgb(t.accent_text);
    u.secondary = hover(t).alpha(1.0).mix(rgb(t.bg), 0.4);
    u.secondary_foreground = rgb(t.text);
    u.danger = rgb(t.danger);
    u.danger_hover = rgb(t.danger).mix(rgb(t.text), 0.12);
    u.danger_active = rgb(t.danger).mix(rgb(t.text), 0.22);
    u.success = rgb(t.success);
    u.warning = rgb(t.warning);
    u.ring = rgb(t.focus_ring).alpha(0.35);
    u.scrim = rgba(t.scrim);
    u.tooltip = rgb(t.tooltip_bg);
    u.tooltip_foreground = rgb(t.tooltip_fg);
    u.selection = rgba(t.selection);
    u.font_size = 13.0;
    u.font_size_sm = 12.0;
    u.radius_sm = 5.0;
    u.radius = 7.0;
    u.radius_lg = 10.0;
    u.control_height_sm = 26.0;
    u.control_height = 30.0;
    u.row_height = 26.0;
    // cpui 自带的过渡（悬停底色、按下、焦点）用 MICRO；其余动效都显式取令牌。
    u.motion = if antheia_theme::motion::reduced() { 0.0 } else { antheia_theme::motion::MICRO.as_secs_f32() };
    let _ = base_font;
    u
}

/// 图标表：界面里用到的名字 → 矢量图标。新图标只加在这里。
pub(crate) fn icon(name: &str) -> IconName {
    use IconName as I;
    match name {
        "file-plus" => I::FilePlus,
        "folder-open" => I::FolderOpen,
        "folder" => I::Folder,
        "search" => I::Search,
        "save" => I::Save,
        "x" => I::Close,
        "chevron-right" => I::ChevronRight,
        "chevron-down" => I::ChevronDown,
        "arrow-left" => I::ArrowLeft,
        "keyboard" => I::Keyboard,
        "panel-left" => I::Sidebar,
        "moon" => I::Moon,
        "sun" => I::Sun,
        "code" => I::Code,
        "file-text" => I::FileText,
        "bold" => I::Bold,
        "italic" => I::Italic,
        "strikethrough" => I::Strikethrough,
        "highlighter" => I::Highlight,
        "heading-1" => I::Heading1,
        "heading-2" => I::Heading2,
        "heading-3" => I::Heading3,
        "pen-line" => I::Text,
        "undo-2" => I::Undo,
        "redo-2" => I::Redo,
        "scissors" => I::Scissors,
        "copy" => I::Copy,
        "clipboard" => I::Clipboard,
        "square-check" => I::SquareCheck,
        "plus" => I::Plus,
        "minus" => I::Minus,
        "maximize" => I::WindowMaximize,
        "restore" => I::WindowRestore,
        "pencil" => I::Edit,
        "code-xml" => I::AngleBrackets,
        "columns-2" => I::SplitView,
        "book-open" => I::SingleColumn,
        "settings" => I::Settings,
        "table" => I::Table,
        "image" => I::Image,
        "crop" => I::Crop,
        "external-link" => I::ExternalLink,
        "link" => I::Link,
        "superscript" => I::Sigma,
        "quote" => I::Quote,
        "list" => I::List,
        "list-ordered" => I::ListOrdered,
        "arrow-up-to-line" => I::ArrowUp,
        "arrow-down-to-line" => I::ArrowDown,
        "arrow-left-to-line" => I::Outdent,
        "arrow-right-to-line" => I::Indent,
        "row-minus" => I::TableRowRemove,
        "column-minus" => I::TableColumnRemove,
        "trash-2" => I::Trash,
        "info" => I::Info,
        "history" => I::History,
        "timer" => I::Timer,
        "check" => I::Check,
        "ellipsis" => I::More,
        "divider" => I::Divider,
        "brush" => I::Brush,
        "braces" => I::Braces,
        "file-code" => I::FileCode,
        _ => I::File,
    }
}

/// 按动效令牌造一个 cpui 动效：时长取令牌，曲线取标准曲线；「减少动效」时为 0。
pub(crate) fn motion(d: std::time::Duration) -> cpui::Motion {
    use antheia_theme::motion as m;
    let secs = if m::reduced() { 0.0 } else { d.as_secs_f32() };
    let [a, b, c, e] = m::STANDARD_CURVE;
    cpui::Motion::new(secs).cubic_bezier(a, b, c, e)
}
