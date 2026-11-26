//! 侧栏行：大纲 / 文件 / 目录 / 最近文件行，折叠动效与拖拽预览。

use super::*;

/// 侧栏大纲行。等高 26px（uniform_list 的前提），缩进与折叠按钮照旧。
///
/// ## 高光为什么是「整行」而不是「文字宽度」
///
/// 用户原话：「大纲里面的高光，应该覆盖整个大纲」。之前高光就是背景色
/// 刷在这个盒子身上，但盒子**没有 `w_full()`** —— 它是
/// `uniform_list` 的行根，宽度由内容撑开（`flex` 行里的子项默认
/// `flex-shrink: 0`、宽度取 max-content），于是 `flex_1()` 的文字区
/// 拿到的是「恰好够放下标题」的宽度：标题越短，高光条越短，缩进越深
/// 高光越靠右。看起来就像高亮「跟着光标跑」，而不是「这一节被选中」。
///
/// 修法两件事，缺一不可：
///   1. 行根加 `w_full()` —— 撑满 `uniform_list` 给的宽度；
///   2. 里面那块走 `flex_1()` 的盒子自己**不再** `flex_1()` 撑文字区，
///      而是文字区用 `flex_1()` 吃掉剩余宽度 —— 这本来就在，但前提是
///      行根先有确定宽度，否则 `flex_1()` 分的是「0 剩余空间」。
///
/// ## 高光为什么是「内缩圆角 pill」（Apple 重做）
///
/// 旧版是「整行满宽底色 + 左缘 2px 竖条」：竖条必须**始终占位**
/// （不激活时画成全透明），否则高亮一移动整列标题会横抖 2px。
/// 改成左右各缩 6px 的圆角 pill 之后这个问题不存在了 —— pill 跟着
/// 行走，不贴边、不推文字；「当前节」用 accent 淡染与悬停的中性灰
/// 在色相上区分。竖条与它的占位边框一并移除。
#[allow(clippy::too_many_arguments)]
pub(crate) fn sidebar_outline_row(
    k: usize,
    item: &OutlineItem,
    has_children: bool,
    is_active: bool,
    motion: RowMotion,
    // 键盘选中行（BACKLOG S3）。与 `is_active`（“当前读到哪一节”）分开：
    // 选中是“你接下来按 Enter 会去哪”，两者可以不在同一行。
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let offset = item.offset;
    // 按层级缩进，最多缩 5 级，再深也只差这么点
    let indent = ((item.level as f32) - 1.0).min(5.0) * 12.0;
    let size = match item.level {
        1 => 13.0,
        2 => 12.5,
        _ => 12.0,
    };
    let collapse_editor = editor.clone();
    // 三块内容各自成变量，好让 `with_animation` 只包住「高光底色」那一层。
    //
    // 为什么要把高光和文字拆开：`with_animation` 会把元素包成一个看不到
    // 内部结构的包装类型，包进去就再也没法往里补子节点了。之前高光直接
    // 刷在行根上，行根同时是文字容器 —— 想在文字**下面**垫一层满宽底色
    // 就必须先拆。
    let gutter = if has_children {
        gpui::div()
            .id(SharedString::from(format!("outline-toggle-{offset}")))
            .w(px(14.0))
            .cursor(gpui::CursorStyle::PointingHand)
            .flex()
            .items_center()
            .child(chevron(motion.turn, crate::theme_bridge::hsla(theme.text_muted)))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                collapse_editor.update(cx, |e, cx| e.toggle_outline_collapsed(k, cx));
            })
            .into_any_element()
    } else {
        gpui::div().w(px(14.0)).child("").into_any_element()
    };
    let label: gpui::AnyElement = gpui::div()
        // 吃掉剩余宽度：这样即使标题很短，「整行」也成立（行根已经是
        // `w_full()`，这一层 `flex_1()` 守住的是**未来**它变成 flex 子项
        // 的那天 —— 去掉它，短标题的高光又会缩回文字宽）。
        .flex_1()
        // 长标题必须截断而不是把侧栏撑宽：`uniform_list` 的行宽取自列表宽，
        // 文字溢出会画出侧栏边界。`overflow_hidden` + `nowrap` 是这一行的
        // 「单行」约定（行高 26px 是 uniform_list 的前提，折行就错位）。
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(item.title.clone())
        .into_any_element();

    let mut row = gpui::div()
        .id(SharedString::from(format!("outline-{offset}")))
        .cursor(gpui::CursorStyle::PointingHand)
        // ⚠️ 高光覆盖整行的关键：行根必须撑满 `uniform_list` 给的宽度。
        // 不加它，行宽 = 内容宽（标题多长就多宽），高光自然只有文字宽。
        // 详细来龙去脉见函数头注释。
        .w_full()
        .h(px(26.0))
        .px(px(6.0))
        .pl(px(6.0 + indent))
        .relative()
        .group(crate::list_row::ROW_GROUP)
        .text_color(crate::theme_bridge::hsla(if is_active {
            theme.accent
        } else if item.level <= 2 {
            theme.text
        } else {
            theme.text_muted
        }))
        .text_size(px(size))
        .font_family(fonts.body.family.clone())
        .flex()
        .items_center()
        .opacity(motion.reveal)
        .mt(px(-REVEAL_DROP * (1.0 - motion.reveal)));
    // 高光层：一行只有一块（`list_row`）。**绝对定位**而不是刷在行根上：
    // 不参与 flex 布局，加不加它都不影响缩进与文字位置。
    //   * 「当前节」= accent 淡染，与悬停的中性灰在色相上区分；
    //   * 仅键盘选中 = 比悬停深一档的中性灰；悬停只在空闲行出现。
    // 淡入：动画 id 带下标 —— 高亮移到别处时新的一行从头播一遍；
    // 停在原地时状态不变，播完不再请求下一帧。
    let state = crate::list_row::RowState::of(selected, is_active);
    let layer = crate::list_row::row_highlight_layer(state, theme);
    row = if state == crate::list_row::RowState::Idle {
        row.child(layer)
    } else {
        row.child(layer.with_animation(
            ("outline-hl", k as u32),
            crate::motion::enter(),
            |d, delta| d.opacity(delta),
        ))
    };
    row = row
        .child(gutter)
        .child(label)
        .on_click({
            let editor = editor.clone();
            move |_, _w, cx| editor.update(cx, |e, cx| e.scroll_to_outline(k, cx))
        });
    // ⚠️ **分支的两端必须类型一致**：给 `row` 加 `child(...)` 返回的还是
    // 带 `id` 的 `Stateful<Div>`，而 `into_any_element()` 返回 `AnyElement`。
    // 旧版在 if/else 两端分别收口；现在高光层只在上面一处加，直接收口。
    row.into_any_element()
}

/// 侧栏文件行。行上没有常驻图标：重命名 / 删除走右键菜单、F2 / Delete
/// 与慢双击；整行可拖动排序。
#[allow(clippy::too_many_arguments)]
pub(crate) fn sidebar_file_row(
    pos: usize,
    path: PathBuf,
    depth: usize,
    reveal: f32,
    current: Option<&std::path::Path>,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    show_file_extensions: bool,
    rename: Option<&(PathBuf, Entity<crate::text_field::TextField>)>,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let is_cur = current == Some(path.as_path());
    let label = crate::session::display_file_name(&path, show_file_extensions);
    let faint = crate::theme_bridge::hsla(theme.text_faint);
    let drop_bg = crate::theme_bridge::hsla_alpha(theme.hover);
    let drop_path = path.clone();
    let drop_editor = editor.clone();
    let hover_target = path.clone();
    let drag = FileDrag { path: path.clone(), label: label.clone(), color: faint, surface: crate::theme_bridge::hsla(theme.surface_alt) };
    let row = gpui::div()
        .id(gpui::ElementId::Path(std::sync::Arc::from(path.as_path())))
        .w_full()
        .h(px(26.0))
        .pl(px(8.0 + depth as f32 * 12.0))
        .pr(px(8.0))
        .rounded_sm()
        .opacity(reveal)
        .mt(px(-REVEAL_DROP * (1.0 - reveal)))
        .flex()
        .items_center()
        .drag_over::<FileDrag>(move |style, drag, _, _| {
            if drag.path != hover_target && drag.path.parent() == hover_target.parent() {
                style.bg(drop_bg)
            } else {
                style
            }
        })
        .on_drop::<FileDrag>(move |drag, _, cx| {
            drop_editor.update(cx, |editor, cx| editor.reorder_file(&drag.path, &drop_path, cx));
        })
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone());
    // 一行一层高亮（`list_row`）：当前文件 accent 淡染、键盘选中深一档、
    // 悬停只在空闲行出现 —— 三者同一圆角同一内缩，不再叠成两个框。
    let row = crate::list_row::with_row_layer(
        row,
        crate::list_row::RowState::of(selected, is_cur),
        theme,
    );

    if let Some((_, field)) = rename.filter(|(target, _)| *target == path) {
        let key_editor = editor.clone();
        let click_editor = editor.clone();
        // 原位编辑：输入框占住文字原来的位置。左移 4px 再补回 4px 内边距，
        // 文字横坐标与静止时完全一致；焦点环是绝对定位的描边层，不占布局。
        let ring = crate::theme_bridge::rgba(theme.accent, 0.55);
        let field_box = gpui::div()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(22.0))
            .ml(px(-4.0))
            .pl(px(4.0))
            .pr(px(2.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .bg(crate::theme_bridge::hsla(theme.bg))
            .child(field.clone())
            .child(
                gpui::div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(ring),
            );
        return row
            .child(field_box)
            .on_mouse_down_out(move |_, window, cx| {
                click_editor.update(cx, |editor, cx| editor.commit_rename(false, window, cx));
            })
            .on_key_down(move |event, window, cx| {
                key_editor.update(cx, |editor, cx| match event.keystroke.key.as_str() {
                    "enter" => {
                        editor.commit_rename(true, window, cx);
                        cx.stop_propagation();
                    }
                    "escape" => {
                        editor.finish_rename(window, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                });
            })
            .into_any_element();
    }
    let menu_ed = editor.clone();
    let menu_path = path.clone();
    row
        .cursor(gpui::CursorStyle::PointingHand)
        .child(gpui::div().flex_1().min_w_0().truncate().child(label))
        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
        .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            menu_ed.update(cx, |e, cx| e.open_file_menu(pos, menu_path.clone(), ev.position, window, cx));
        })
        .on_click({
            let editor = editor.clone();
            move |ev: &gpui::ClickEvent, window, cx| {
                editor.update(cx, |e, cx| {
                    e.sidebar_file_clicked(pos, path.clone(), ev.click_count(), window, cx)
                });
            }
        })
        .into_any_element()
}

/// 树里的一个**目录**行（BACKLOG S6）：点击折叠/展开。
///
/// 缩进用 `padding_left` 而不是嵌套 div：行高必须恒为 26px
/// （`uniform_list` 的前提），而嵌套会给布局多一层自由度。
#[allow(clippy::too_many_arguments)]
pub(crate) fn sidebar_dir_row(
    pos: usize,
    rel: &std::path::Path,
    abs: &std::path::Path,
    name: &str,
    depth: usize,
    collapsed: bool,
    motion: RowMotion,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let indent = 6.0 + depth as f32 * 12.0;
    let toggle_ed = editor.clone();
    let rel_owned = rel.to_path_buf();
    let menu_ed = editor.clone();
    let menu_rel = rel.to_path_buf();
    let menu_abs = abs.to_path_buf();
    let row = gpui::div()
        .id(SharedString::from(format!("tree-dir-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(26.0))
        .pl(px(indent))
        .pr(px(8.0))
        .flex()
        .items_center()
        .gap_1()
        .opacity(motion.reveal)
        .mt(px(-REVEAL_DROP * (1.0 - motion.reveal)));
    // 一行一层高亮（`list_row`）：键盘选中深一档、悬停只在空闲行出现，
    // 与文件行同一圆角同一内缩。
    crate::list_row::with_row_layer(row, crate::list_row::RowState::of(selected, false), theme)
        .text_color(
crate::theme_bridge::hsla(theme.text_muted))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        .child(chevron(motion.turn, crate::theme_bridge::hsla(theme.text_faint)))
        .child(gpui::div().flex_1().min_w_0().truncate().child(name.to_string()))
        .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            menu_ed.update(cx, |e, cx| {
                e.open_dir_menu(pos, menu_rel.clone(), menu_abs.clone(), collapsed, ev.position, window, cx)
            });
        })
        .on_click(move |_, _, cx| {
            toggle_ed.update(cx, |e, cx| {
                e.sidebar_cursor = Some(pos);
                e.toggle_dir_collapsed(rel_owned.clone(), cx);
                e.sidebar_cursor = Some(pos);
            });
        })
        .into_any_element()
}

/// 树形行的折叠动效：`turn` 是箭头从「▸」到「▾」的进度，`reveal` 是
/// 刚露出的子项的淡入下落进度。都只改绘制（透明度 + 行内位移）：
/// `uniform_list` 要求等高行，高度插值会破坏虚拟列表，所以不做。
#[derive(Clone, Copy)]
pub(crate) struct RowMotion {
    pub(crate) turn: f32,
    pub(crate) reveal: f32,
}

impl RowMotion {
    pub(crate) fn settled(expanded: bool) -> Self {
        Self { turn: if expanded { 1.0 } else { 0.0 }, reveal: 1.0 }
    }
}

/// 子项露出时从上方落下的距离（px）。
pub(crate) const REVEAL_DROP: f32 = 6.0;

/// Lucide 箭头：`turn` 0 朝右（收起）、1 朝下（展开）。
pub(crate) fn chevron(turn: f32, color: gpui::Hsla) -> gpui::Svg {
    gpui::svg()
        .path("icons/chevron-right.svg")
        .size(px(12.0))
        .flex_shrink_0()
        .text_color(color)
        .with_transformation(gpui::Transformation::rotate(gpui::radians(
            turn * std::f32::consts::FRAC_PI_2,
        )))
}

#[derive(Clone)]
pub(crate) struct FileDrag {
    path: PathBuf,
    label: String,
    color: gpui::Hsla,
    surface: gpui::Hsla,
}

impl Render for FileDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded_sm()
            .bg(self.surface)
            .text_color(self.color)
            .text_size(px(12.0))
            .child(self.label.clone())
    }
}

/// 侧栏「最近」行。数据来自 settings.recent，点击直接打开。
pub(crate) fn sidebar_recent_row(
    pos: usize,
    path_str: &str,
    current: Option<&std::path::Path>,
    selected: bool,
    theme: &Theme,
    fonts: &Fonts,
    show_file_extensions: bool,
    editor: &Entity<Editor>,
) -> gpui::AnyElement {
    let path = PathBuf::from(path_str);
    let is_cur = current == Some(path.as_path());
    let label = crate::session::display_file_name(&path, show_file_extensions);
    let row = gpui::div()
        .id(SharedString::from(format!("recent-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .w_full()
        .h(px(26.0))
        .px(px(8.0))
        .text_color(crate::theme_bridge::hsla(if is_cur {
            theme.accent
        } else {
            theme.text_muted
        }))
        .text_size(px(12.0))
        .font_family(fonts.body.family.clone())
        .flex()
        .items_center();
    // 一行一层高亮（与文件行同款，见 `list_row`）。
    crate::list_row::with_row_layer(row, crate::list_row::RowState::of(selected, is_cur), theme)
        .child(gpui::div().flex_1().min_w_0().truncate().child(label))
        .on_click({
            let editor = editor.clone();
            move |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.request_file_action(FileAction::Open(path.clone()), window, cx)
                });
            }
        })
        .into_any_element()
}
