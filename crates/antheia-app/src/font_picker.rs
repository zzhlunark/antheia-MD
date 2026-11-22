//! 设置面板「字体」行的选择器。
//!
//! ## 为什么把自由文本框换成选择器
//!
//! 字体族名必须与系统里的**一字不差**，手打极易写错；写错了
//! `Fonts::resolve` 会静默落回候选链 —— 用户以为换上了，实际没有。
//! 选择器列出系统真实存在的族名（`TextSystem::all_font_names()`，
//! 含启动时内嵌的 HarmonyOS Sans SC），点选即生效；每行用**该字体
//! 本身**渲染它的名字，用户看到的行就是启用后的样子。
//!
//! 「默认」恒置顶：`settings.font_family` 留空即回到探测链
//! （头部是内嵌的 HarmonyOS Sans SC）。列表用 `uniform_list`
//! 虚拟滚动 —— Windows 上几百个族名全量建行会拖慢每次按键。

use std::sync::Arc;

use gpui::{
    div, prelude::*, px, AnimationExt, Context, Entity, MouseButton, ScrollStrategy, SharedString,
    svg,
};

use crate::editor::Editor;
use crate::theme_bridge::{self as tb, Fonts};
use antheia_theme::Theme;
use crate::text_field::TextField;

/// 列表行高（`uniform_list` 等高行的前提）。
const ROW_H: f32 = 28.0;
/// 列表可视高度上限。
const LIST_MAX_H: f32 = 320.0;
/// 面板宽度。
const PANEL_W: f32 = 320.0;

/// 列表的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontEntry {
    /// 「默认」—— `settings.font_family` 留空。携带当前实际生效的族名做展示。
    Default(String),
    /// 一个系统里真实存在的族名。
    Family(String),
}

impl FontEntry {
    /// 这一行是不是当前生效值。
    fn is_current(&self, setting: &str) -> bool {
        let setting = setting.trim();
        match self {
            FontEntry::Default(_) => setting.is_empty(),
            FontEntry::Family(n) => setting.eq_ignore_ascii_case(n),
        }
    }
}

pub struct FontPicker {
    /// 打开时枚举一次的系统族名（已排序去重，含内嵌 HarmonyOS Sans SC）。
    families: Vec<String>,
    pub query: Entity<TextField>,
    pub selected: usize,
    pub scroll: gpui::UniformListScrollHandle,
    /// 键盘移动选中项后想滚到哪一行。`uniform_list` 的 `scroll_to_item`
    /// 要等下一次布局才生效，所以记下来在 render 里消费。
    want_scroll: Option<usize>,
}

impl FontPicker {
    /// 过滤后的行。「默认」命中查询（或查询为空）时恒置顶。
    fn entries(&self, default_family: &str, query: &str) -> Vec<FontEntry> {
        let q = query.trim().to_lowercase();
        let default_label = format!("默认（{default_family}）").to_lowercase();
        let mut out = Vec::new();
        if q.is_empty() || default_label.contains(&q) {
            out.push(FontEntry::Default(default_family.to_string()));
        }
        for f in &self.families {
            if q.is_empty() || f.to_lowercase().contains(&q) {
                out.push(FontEntry::Family(f.clone()));
            }
        }
        out
    }

    /// ↑/↓ 移动选中项。命中数由调用方按当前查询算出（与渲染共用一份
    /// `entries`），这里只夹边界、记下要滚动到的行。
    pub(crate) fn move_selection(&mut self, delta: isize, hit_count: usize) {
        if hit_count == 0 {
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, hit_count as isize - 1) as usize;
        if next != self.selected {
            self.selected = next;
            self.want_scroll = Some(next);
        }
    }
}

impl Editor {
    /// 当前查询下的命中数（keys.rs 的 ↑/↓ 用它夹选中边界）。
    /// 与渲染共用同一份 `entries`，两边的下标才对得上。
    pub(crate) fn font_picker_hit_count(&self, cx: &Context<Self>) -> usize {
        let Some(picker) = self.font_picker.as_ref() else {
            return 0;
        };
        let query_text = picker.query.read(cx).text.clone();
        let default_family = self.fonts.body.family.to_string();
        picker.entries(&default_family, &query_text).len()
    }

    /// 打开字体选择器（设置面板「字体」行）。
    ///
    /// 族名在打开那一刻枚举一次并缓存进 `FontPicker`：DirectWrite 的
    /// 枚举不便宜，不该在每次按键过滤时重来。
    pub(crate) fn open_font_picker(&mut self, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        let mut families: Vec<String> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        // 排序去重。大小写不敏感：DirectWrite 报的族名写法不保证一致。
        families.sort_by_key(|f| f.to_lowercase());
        families.dedup_by(|a, b| a.eq_ignore_ascii_case(b));

        let theme = self.theme.clone();
        let query = cx.new(|cx| {
            let mut f = TextField::new("筛选字体…", cx);
            f.color = tb::hsla(theme.text);
            f.background = tb::hsla(theme.bg);
            f
        });
        let mut picker = FontPicker {
            families,
            query,
            selected: 0,
            scroll: gpui::UniformListScrollHandle::new(),
            want_scroll: None,
        };
        // 打开就把当前生效的那一行滚进视野 —— 一眼看到「现在用的是哪个」。
        let default_family = self.fonts.body.family.to_string();
        picker.want_scroll = picker
            .entries(&default_family, "")
            .iter()
            .position(|e| e.is_current(&self.settings.font_family));
        self.font_picker = Some(picker);
        self.pending_font_focus = true;
        cx.notify();
    }

    /// 应用选中行并关闭选择器。焦点还给正文 —— 选择器关了，查询框
    /// 的实体也 drop 了，焦点若留在上面，之后所有按键都会被吞掉。
    pub(crate) fn apply_font_picker(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(picker) = self.font_picker.as_ref() else {
            return;
        };
        let query_text = picker.query.read(cx).text.clone();
        let default_family = self.fonts.body.family.to_string();
        let Some(entry) = picker
            .entries(&default_family, &query_text)
            .get(picker.selected)
            .cloned()
        else {
            return;
        };
        self.font_picker = None;
        let name = match entry {
            FontEntry::Default(_) => String::new(),
            FontEntry::Family(n) => n,
        };
        self.set_font_family(name, cx);
        self.focus.focus(window);
    }

    /// 关闭选择器不改字体（Esc / 点面板外）。
    pub(crate) fn close_font_picker(&mut self, cx: &mut Context<Self>) {
        if self.font_picker.take().is_some() {
            cx.notify();
        }
    }

    /// 应用字体族：空 = 回自动探测；否则重建 Fonts 并 epoch 自增
    /// （全部 shape 缓存按字体代失效）。选择器给出的名字都真实存在，
    /// 但用户手改 settings.json 写进来的名字可能不存在 —— resolve
    /// 的候选链兜底，不会 panic。
    pub(crate) fn set_font_family(&mut self, name: String, cx: &mut Context<Self>) {
        self.settings.font_family = name;
        crate::session::save(&self.settings);
        let old_epoch = self.fonts.epoch;
        self.fonts = Fonts::resolve(
            cx.text_system(),
            Some(self.settings.font_family.trim()).filter(|f| !f.is_empty()),
        );
        self.fonts.epoch = old_epoch.wrapping_add(1);
        self.reset_caret_blink();
        cx.notify();
    }

    /// 字体选择器浮层。挂在设置面板之上（挂载顺序在后 = 更高一层）：
    /// 透明捕获层负责「点面板外就关」，面板本体像命令面板一样配色。
    pub(crate) fn render_font_picker(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(picker) = self.font_picker.as_mut() else {
            return div().into_any_element();
        };
        let theme = self.theme.clone();
        let fonts = self.fonts.clone();
        // 进场动画序号（render 里从无到有的那一帧 +1，见 mod.rs）。
        let enter_seq = self.font_picker_enter_seq;
        let default_family = fonts.body.family.to_string();
        let current = self.settings.font_family.clone();
        let ed = cx.entity();

        let query_text = picker.query.read(cx).text.clone();
        let entries = Arc::new(picker.entries(&default_family, &query_text));
        if picker.selected >= entries.len() {
            picker.selected = entries.len().saturating_sub(1);
        }
        if let Some(i) = picker.want_scroll.take() {
            picker.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        let selected = picker.selected;
        let count = entries.len();

        let rows = Arc::clone(&entries);
        let t = theme.clone();
        let row_fonts = fonts.clone();
        let row_ed = ed.clone();
        let cur = current.clone();
        let list = gpui::uniform_list(
            "antheia-font-picker-list",
            entries.len(),
            move |range, _w, _cx| {
                range
                    .filter_map(|pos| {
                        let entry = rows.get(pos)?;
                        Some(font_row(
                            pos,
                            entry,
                            pos == selected,
                            entry.is_current(&cur),
                            &t,
                            &row_fonts,
                            &row_ed,
                        ))
                    })
                    .collect()
            },
        )
        .track_scroll(picker.scroll.clone())
        .flex_1()
        .min_h_0();

        let panel = div()
            .id("antheia-font-picker")
            .flex()
            .flex_col()
            .w(px(PANEL_W))
            .rounded_lg()
            .border_1()
            .border_color(tb::hsla(theme.border))
            .bg(tb::hsla(theme.surface))
            .shadow_lg()
            // 点面板本体不触发外层捕获层的「点击关闭」
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(tb::hsla(theme.border))
                    .child(picker.query.clone()),
            )
            .child(
                div()
                    .h(px(LIST_MAX_H))
                    .flex()
                    .flex_col()
                    // 滚轮止步于列表：不穿透给下面的正文
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .child(list),
            )
            .child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(tb::hsla(theme.border))
                    .text_size(px(11.0))
                    .font_family(fonts.body.family.clone())
                    .text_color(tb::hsla(theme.text_faint))
                    .child(format!("{count} 个字体")),
            )
            // 进场：淡入 + 4px 上滑，每次打开重放（id 带序号）。
            .with_animation(
                ("font-picker-panel", enter_seq),
                gpui::Animation::new(std::time::Duration::from_millis(
                    crate::editor::PANEL_ENTER_MS,
                )),
                |d, delta| d.opacity(delta).mt(px(4.0 * (1.0 - delta))),
            );

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            // 透明捕获层：点选择器外面 = 关选择器（设置面板留在原地）。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| {
                    e.close_font_picker(cx);
                    e.focus.focus(window);
                }),
            )
            .child(panel)
            .into_any_element()
    }
}

/// 一行字体。预览用**该字体本身**渲染名字 —— 所见即所得；
/// 「默认」行用当前解析到的正文字体。
#[allow(clippy::too_many_arguments)]
fn font_row(
    pos: usize,
    entry: &FontEntry,
    is_sel: bool,
    is_cur: bool,
    theme: &Theme,
    fonts: &Fonts,
    editor: &Entity<Editor>,
) -> gpui::Stateful<gpui::Div> {
    let (label, preview_family) = match entry {
        FontEntry::Default(fam) => (format!("默认（{fam}）"), SharedString::from(fam.clone())),
        FontEntry::Family(n) => (n.clone(), SharedString::from(n.clone())),
    };
    let hover_ed = editor.clone();
    let click_ed = editor.clone();
    div()
        .id(SharedString::from(format!("font-{pos}")))
        .cursor(gpui::CursorStyle::PointingHand)
        .h(px(ROW_H))
        .mx(px(4.0))
        .px(px(10.0))
        .rounded_sm()
        .flex()
        .items_center()
        .gap_2()
        .when(is_sel, |d| d.bg(tb::hsla_alpha(theme.hover)))
        .hover(move |d| d.bg(tb::hsla_alpha(theme.hover)))
        .text_color(tb::hsla(if is_sel || is_cur {
            theme.accent
        } else {
            theme.text
        }))
        .text_size(px(12.5))
        .font_family(preview_family)
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when(is_cur, |d| {
            d.child(
                svg()
                    .path("icons/check.svg")
                    .size(px(12.0))
                    .text_color(tb::hsla(theme.accent)),
            )
        })
        // 悬停即选中（与命令面板同一手感），点击即生效
        .on_hover(move |_, _, cx| {
            hover_ed.update(cx, |e, cx| {
                if let Some(p) = e.font_picker.as_mut() {
                    p.selected = pos;
                    cx.notify();
                }
            });
        })
        .on_click(move |_, window, cx| {
            click_ed.update(cx, |e, cx| e.apply_font_picker(window, cx));
        })
}
