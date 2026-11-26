//! 设置页（Ctrl+,）：左侧搜索框 + 分类导航，右侧分组卡片。
//!
//! - 清单在 `registry` / `catalog`（声明式：标题、提示、关键词、控件与读写函数），
//!   搜索在 `search`，绘制在`view`；这里只管状态、开合与键盘。
//! - 每一项**改完立即生效并落盘**，没有「应用」按钮。
//! - 键盘：打开即聚焦搜索框；`↑` / `↓` 在可见行间移动，`Enter` 激活
//!   （开关翻转、分段 / 步进取下一档，`Shift+Enter` 取上一档），
//!   `Tab` / `Shift+Tab` 换分类；`Esc` 先清空搜索、再关闭。

mod catalog;
mod controls;
pub(crate) mod registry;
pub(crate) mod search;
mod view;

#[cfg(test)]
mod tests;

use gpui::{AppContext, Context, Entity, Window};

use super::Editor;
use crate::text_field::TextField;
use registry::{Category, Control, all, in_category};

pub struct SettingsPage {
    pub category: Category,
    pub query: Entity<TextField>,
    /// 可见行（当前分类或搜索结果）里的选中下标。
    pub selected: usize,
    pub scroll: gpui::ScrollHandle,
    /// 键盘移动后要滚进视野的行（下一帧布局后由 `view` 消费）。
    pub(super) want_scroll: bool,
}

impl SettingsPage {
    pub fn new(cx: &mut Context<Editor>) -> Self {
        Self {
            category: Category::General,
            query: cx.new(|cx| TextField::new("搜索设置", cx)),
            selected: 0,
            scroll: gpui::ScrollHandle::new(),
            want_scroll: false,
        }
    }
}

/// 此刻可见的行（全表下标）：有查询时是搜索结果，否则是当前分类。
pub(crate) fn visible_rows(page: &SettingsPage, query: &str) -> Vec<usize> {
    if query.trim().is_empty() {
        in_category(page.category)
    } else {
        search::search(query).into_iter().map(|h| h.index).collect()
    }
}

impl Editor {
    /// 打开设置页，焦点进搜索框（Ctrl+, / 标题栏 / 命令面板共用）。
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme.clone();
        self.settings_page.query.update(cx, |f, cx| {
            f.set_text(String::new(), cx);
            f.color = crate::theme_bridge::hsla(theme.text);
            f.background = crate::theme_bridge::hsla(theme.surface);
        });
        self.settings_page.selected = 0;
        self.show_settings = true;
        self.settings_page.query.read(cx).focus.focus(window);
        cx.notify();
    }

    /// 关闭设置页，并把焦点还给正文。
    ///
    /// 焦点若留在搜索框 / 字体查询框上，`handle_key` 的焦点门禁会吞掉
    /// 所有按键 —— 症状就是「光标完全动不了」。
    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_font_picker(cx);
        self.show_settings = false;
        self.focus.focus(window);
        cx.notify();
    }

    /// 字体选择器关掉后焦点回哪：设置页还开着就回搜索框，否则回正文。
    pub(crate) fn refocus_after_font_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_settings {
            self.settings_page.query.read(cx).focus.focus(window);
        } else {
            self.focus.focus(window);
        }
    }

    fn settings_query(&self, cx: &Context<Self>) -> String {
        self.settings_page.query.read(cx).text.clone()
    }

    /// 设置页开着时的导航键：`escape` / `up` / `down` / `tab` / `enter`。
    pub(crate) fn settings_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.settings_query(cx);
        let rows = visible_rows(&self.settings_page, &query);
        let page = &mut self.settings_page;
        match key {
            "escape" if !query.is_empty() => {
                page.query.update(cx, |f, cx| f.set_text(String::new(), cx));
                page.selected = 0;
            }
            "escape" => self.close_settings(window, cx),
            "up" | "down" => {
                let last = rows.len().saturating_sub(1);
                page.selected = if key == "up" {
                    page.selected.saturating_sub(1)
                } else {
                    (page.selected + 1).min(last)
                };
                page.want_scroll = true;
            }
            "tab" => {
                let i = Category::ALL
                    .iter()
                    .position(|c| *c == page.category)
                    .unwrap_or(0);
                let n = Category::ALL.len();
                let next = if shift { (i + n - 1) % n } else { (i + 1) % n };
                self.select_settings_category(Category::ALL[next], cx);
            }
            "enter" => {
                if let Some(&ix) = rows.get(page.selected) {
                    self.activate_setting(ix, !shift, window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// 切到某个分类（导航点击 / Tab）：清空搜索，选中第一行，滚回顶部。
    pub(crate) fn select_settings_category(&mut self, c: Category, cx: &mut Context<Self>) {
        let page = &mut self.settings_page;
        page.category = c;
        page.selected = 0;
        page.scroll.set_offset(gpui::Point::default());
        page.query.update(cx, |f, cx| f.set_text(String::new(), cx));
        cx.notify();
    }

    /// 激活一项：开关翻转；分段 / 步进按 `forward` 取下一档或上一档
    /// （分段循环、步进夹在范围内）；字体打开选择器；动作执行。
    pub(crate) fn activate_setting(
        &mut self,
        ix: usize,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match all()[ix].control {
            Control::Toggle { get, set } => {
                let v = !get(self);
                set(self, v, window, cx);
            }
            Control::Choice { options, get, set } => {
                let n = options.len();
                let next = match get(self) {
                    Some(i) if forward => (i + 1) % n,
                    Some(i) => (i + n - 1) % n,
                    None => 0,
                };
                set(self, next, window, cx);
            }
            Control::Stepper {
                min,
                max,
                step,
                get,
                set,
                ..
            } => {
                let v = get(self) + if forward { step } else { -step };
                set(self, v.clamp(min, max), window, cx);
            }
            Control::Font => self.open_font_picker(window, cx),
            Control::Action { run, .. } => run(self, window, cx),
            Control::Info(_) | Control::Keys(_) => {}
        }
        cx.notify();
    }
}
