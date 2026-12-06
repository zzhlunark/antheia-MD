//! 右键菜单：一份通用的浮层菜单，表格先用，侧栏文件行之后复用。
//!
//! 菜单项是「可选 Lucide 图标 + 名称 + 右侧灰色快捷键 + 动作」，没有说明文字
//! （DESIGN.md 二、三）。只要有一项带图标，整份菜单留出固定宽的图标列，
//! 没有图标的项也空出这一列，名称始终左对齐。动作是 `Editor` 上的闭包，菜单本身不知道
//! 它属于表格还是侧栏 —— 调用方拼好 `MenuEntry` 列表交给
//! [`Editor::open_context_menu`] 即可。
//!
//! ## 动效
//!
//! 进场 `fast`（140ms ease-out-cubic）淡入 + 自上 2px 落位；退场 100ms
//! （约快 30%）淡出 + 上移 2px，播完由定时器摘掉。两段都是一次性的
//! `with_animation`：播完 gpui 不再请求帧，菜单开着时不常驻 60fps。
//! 动效只改菜单自己的绘制坐标，不碰文档几何。

use std::rc::Rc;

use gpui::{
    AnimationExt, Context, MouseButton, Pixels, Point, SharedString, Window, div,
    prelude::*, px,
};

use crate::editor::Editor;
use crate::theme_bridge::hsla;

pub type MenuAction = Rc<dyn Fn(&mut Editor, &mut Window, &mut Context<Editor>)>;

pub enum MenuEntry {
    Item {
        icon: Option<&'static str>,
        label: SharedString,
        shortcut: SharedString,
        danger: bool,
        enabled: bool,
        action: MenuAction,
    },
    Separator,
}

impl MenuEntry {
    pub fn item(
        label: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
        action: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
    ) -> Self {
        Self::Item {
            icon: None,
            label: label.into(),
            shortcut: shortcut.into(),
            danger: false,
            enabled: true,
            action: Rc::new(action),
        }
    }

    /// Lucide 图标名（`assets/icons/<name>.svg`）。
    pub fn icon(mut self, name: &'static str) -> Self {
        if let Self::Item { icon, .. } = &mut self {
            *icon = Some(name);
        }
        self
    }

    /// 破坏性动作（删除）用危险色（文字与图标一起）。
    pub fn danger(mut self, value: bool) -> Self {
        if let Self::Item { danger, .. } = &mut self {
            *danger = value;
        }
        self
    }

    /// 此刻做不了的动作置灰、不响应（例如首行不能上移）。
    pub fn enabled(mut self, value: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled = value;
        }
        self
    }

    fn is_enabled(&self) -> bool {
        matches!(self, Self::Item { enabled: true, .. })
    }
}

const ITEM_H: f32 = 28.0;
const SEPARATOR_H: f32 = 7.0;
const PAD: f32 = 4.0;
const WIDTH: f32 = 248.0;
/// 图标列：16px 图标 + 与名称之间 8px。
const ICON: f32 = 16.0;
const MARGIN: f32 = 8.0;

pub struct ContextMenu {
    /// 指针按下处（窗口坐标）；渲染时夹进窗口。
    pub pos: Point<Pixels>,
    pub entries: Vec<MenuEntry>,
    /// 键盘高亮项（`entries` 下标）。鼠标悬停同样写它，两者不打架。
    pub selected: Option<usize>,
    /// 退场动画进行中：不再接收输入，定时器到点后摘掉。
    pub closing: bool,
    /// 每次打开 +1，动画 id 随之变化 —— 再次打开从头播进场。
    seq: u32,
    /// 执行菜单项前把焦点还给谁（打开菜单的那块：正文或侧栏）。
    /// 一律先聚焦正文的话，侧栏菜单项（重命名等）执行前正文会闪一帧光标。
    return_focus: gpui::FocusHandle,
}

impl ContextMenu {
    fn height(&self) -> f32 {
        2.0 * PAD
            + 2.0
            + self
                .entries
                .iter()
                .map(|e| match e {
                    MenuEntry::Item { .. } => ITEM_H,
                    MenuEntry::Separator => SEPARATOR_H,
                })
                .sum::<f32>()
    }

    /// ↑/↓ 在可用项之间移动高亮，首尾循环。
    pub fn move_selection(&mut self, forward: bool) {
        let n = self.entries.len();
        let mut i = self.selected.unwrap_or(if forward { n - 1 } else { 0 });
        for _ in 0..n {
            i = if forward { (i + 1) % n } else { (i + n - 1) % n };
            if self.entries[i].is_enabled() {
                self.selected = Some(i);
                return;
            }
        }
    }
}

impl Editor {
    pub(crate) fn open_context_menu(
        &mut self,
        pos: Point<Pixels>,
        entries: Vec<MenuEntry>,
        return_focus: gpui::FocusHandle,
        cx: &mut Context<Self>,
    ) {
        self.context_menu_seq += 1;
        self.context_menu_task = None;
        self.context_menu = Some(ContextMenu {
            pos,
            entries,
            selected: None,
            closing: false,
            seq: self.context_menu_seq,
            return_focus,
        });
        cx.notify();
    }

    /// 开始退场；动画播完后摘掉菜单。
    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        if menu.closing {
            return;
        }
        menu.closing = true;
        let seq = menu.seq;
        self.context_menu_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::motion::MICRO)
                .await;
            this.update(&mut cx.clone(), |e, cx| {
                if e.context_menu.as_ref().is_some_and(|m| m.seq == seq) {
                    e.context_menu = None;
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// 菜单开着且没在退场 —— 键盘归它。
    pub(crate) fn context_menu_open(&self) -> bool {
        self.context_menu.as_ref().is_some_and(|m| !m.closing)
    }

    /// 执行第 `index` 项：先收菜单、焦点还给打开菜单的那块，再跑动作；
    /// 动作里打开的新浮层不会被收掉。
    pub(crate) fn run_context_menu_entry(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.context_menu.as_ref() else {
            return;
        };
        let Some(MenuEntry::Item {
            enabled: true,
            action,
            ..
        }) = menu.entries.get(index)
        else {
            return;
        };
        let action = action.clone();
        let return_focus = menu.return_focus.clone();
        self.close_context_menu(cx);
        return_focus.focus(window);
        action(self, window, cx);
        cx.notify();
    }

    /// 菜单开着时的按键：↑/↓ 移高亮、Enter 执行、Esc 关闭，其余吞掉。
    pub(crate) fn context_menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "up" | "down" => {
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.move_selection(key == "down");
                }
                cx.notify();
            }
            "enter" => {
                if let Some(i) = self.context_menu.as_ref().and_then(|m| m.selected) {
                    self.run_context_menu_entry(i, window, cx);
                }
            }
            "escape" => self.close_context_menu(cx),
            _ => {}
        }
    }

    pub(crate) fn render_context_menu(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let theme = &self.theme;

        let text = hsla(theme.text);
        let muted = hsla(theme.text_muted);
        let faint = hsla(theme.text_faint);
        let icon_column = menu
            .entries
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { icon: Some(_), .. }));
        let danger = hsla(theme.danger);
        let border = hsla(theme.border);
        let font = self.fonts.body.family.clone();
        let closing = menu.closing;
        let seq = menu.seq;

        // 夹进窗口：右边放不下往左挪，下边放不下翻到指针上方。
        let size = window.viewport_size();
        let height = menu.height();
        let x = f32::from(menu.pos.x)
            .min(f32::from(size.width) - WIDTH - MARGIN)
            .max(MARGIN);
        let below = f32::from(menu.pos.y);
        let y = if below + height > f32::from(size.height) - MARGIN {
            (below - height).max(MARGIN)
        } else {
            below
        };

        let rows = menu.entries.iter().enumerate().map(|(i, entry)| {
            let MenuEntry::Item {
                icon,
                label,
                shortcut,
                danger: is_danger,
                enabled,
                ..
            } = entry
            else {
                return div()
                    .h(px(1.0))
                    .mx(px(6.0))
                    .my(px((SEPARATOR_H - 1.0) / 2.0))
                    .bg(border)
                    .into_any_element();
            };
            let enabled = *enabled;
            let color = if *is_danger { danger } else { text };
            div()
                .id(("ctx-menu-item", i))
                .h(px(ITEM_H))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .px(px(8.0))
                .rounded(px(theme.radius_sm))
                .text_size(px(12.0))
                .font_family(font.clone())
                .text_color(color)
                .when(!enabled, |d| d.opacity(0.4))
                // 一层底色：选中行深一档且悬停不再改它，空闲行才有悬停色
                // （`list_row`）。
                .when(enabled, |d| {
                    let state = crate::list_row::RowState::of(menu.selected == Some(i), false);
                    crate::list_row::with_row_fill(d, state, theme)
                })
                .when(enabled && !closing, |d| {
                    d.cursor(gpui::CursorStyle::PointingHand)
                        .on_hover(
cx.listener(move |e, hovered: &bool, _, cx| {
                            if *hovered && let Some(menu) = e.context_menu.as_mut() {
                                menu.selected = Some(i);
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |e, _, window, cx| {
                            e.run_context_menu_entry(i, window, cx);
                            cx.stop_propagation();
                        }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when(icon_column, |d| {
                            d.child(match icon {
                                Some(name) => crate::icons::icon(name, ICON, if *is_danger { danger } else { muted })
                                    .into_any_element(),
                                None => div().size(px(ICON)).flex_shrink_0().into_any_element(),
                            })
                        })
                        .child(label.clone()),
                )
                .child(div().text_size(px(11.0)).text_color(faint).child(shortcut.clone()))
                .into_any_element()
        });

        let panel = div()
            .id("ctx-menu")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(WIDTH))
            .p(px(PAD))
            .flex()
            .flex_col()
            .bg(hsla(theme.surface))
            .border_1()
            .border_color(border)
            .rounded(px(theme.radius_md))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(rows);
        let panel = if closing {
            panel
                .with_animation(
                    ("ctx-menu-out", seq as usize),
                    crate::motion::exit(),
                    move |d, t| d.opacity(1.0 - t).top(px(y - 2.0 * t)),
                )
                .into_any_element()
        } else {
            panel
                .with_animation(
                    ("ctx-menu-in", seq as usize),
                    crate::motion::enter(),
                    move |d, t| d.opacity(t).top(px(y - 2.0 * (1.0 - t))),
                )
                .into_any_element()
        };
        // 背板：开着时盖住整窗，点空白只收菜单；右键空白处在表格里则
        // 就地重开（Windows 的习惯），否则同样收起。退场中不拦点击。
        let layer = div()
            .absolute()
            .size_full()
            .when(!closing, |d| {
                d.occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, _, cx| {
                            e.close_context_menu(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|e, ev: &gpui::MouseDownEvent, window, cx| {
                            if !e.open_table_menu_at_point(ev.position, window, cx) {
                                e.close_context_menu(cx);
                            }
                            cx.stop_propagation();
                        }),
                    )
            })
            .child(panel);
        Some(gpui::deferred(layer).with_priority(2).into_any_element())
    }
}
