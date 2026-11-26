//! 未保存内容的恢复提示（A3 / F-03）。
//!
//! 文档区顶部一张淡琥珀色的细卡片：历史图标 +「发现 N 分钟前未保存的内容」
//! + 「恢复」（实心 accent）与「忽略」（平按钮）。只有按钮会动作 ——
//! 早先整条横幅「点哪儿都恢复」，用户只是想点开文档就把草稿灌了进来。
//! `Esc` = 忽略。卡片占一条固定高的布局槽位（`RECOVERY_SLOT_H`，
//! `content_top_y` 同源计入），只淡入、不做高度动画：正文只在出现 /
//! 消失时整体挪一次，不逐帧移动。
//!
//! 数据安全不变：恢复走 `restore_recovery`（先装自己的、再开别家的），
//! 忽略只收起提示，**不删**槽位文件 —— 草稿在正常保存退出时才清掉。

use super::*;
use crate::theme_bridge::{hsla, hsla_alpha, rgba};
use gpui::div;

/// 恢复提示占的布局槽位高度（卡片 40 + 上下各 6）。
pub(crate) const RECOVERY_SLOT_H: f32 = 52.0;
const CARD_H: f32 = 40.0;
const CARD_MAX_W: f32 = 720.0;

/// 所有草稿槽位里最新一份的保存时刻（unix 秒）。编辑器创建时读一次。
pub(crate) fn newest_draft_time() -> Option<u64> {
    crate::session::recoverable_slots()
        .into_iter()
        .filter_map(crate::session::read_recovery)
        .map(|r| r.saved_at)
        .max()
}

/// 「刚才 / N 分钟前 / N 小时前 / N 天前」。
fn age_label(saved_at: u64, now: u64) -> String {
    let secs = now.saturating_sub(saved_at);
    match secs {
        0..60 => "刚才".into(),
        60..3600 => format!("{} 分钟前", secs / 60),
        3600..86400 => format!("{} 小时前", secs / 3600),
        _ => format!("{} 天前", secs / 86400),
    }
}

impl Editor {
    pub(crate) fn recovery_prompt_visible(&self) -> bool {
        self.recovery_available || self.orphan_drafts > 0
    }

    /// 忽略：收起提示（自己的与别家窗口的草稿入口一起），不碰文档、不删草稿。
    pub(crate) fn dismiss_recovery(&mut self, cx: &mut Context<Self>) {
        self.recovery_available = false;
        self.orphan_drafts = 0;
        cx.notify();
    }

    fn recovery_text(&self) -> String {
        let when = self
            .recovery_saved_at
            .map(|t| age_label(t, crate::session::now()))
            .unwrap_or_else(|| "上次".into());
        // 数字开头的「5 分钟前」与汉字之间留空格，「刚才」「上次」紧贴。
        let sep = if when.starts_with(|c: char| c.is_ascii_digit()) { " " } else { "" };
        let count = self.orphan_drafts + usize::from(self.recovery_available);
        if count > 1 {
            format!("发现{sep}{when}未保存的 {count} 份内容")
        } else {
            format!("发现{sep}{when}未保存的内容")
        }
    }

    pub(super) fn render_recovery_prompt(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = &self.theme;
        let editor = cx.entity();
        let ignore_editor = editor.clone();
        let button = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_shrink_0()
                .items_center()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(px(theme.radius_sm))
                .text_size(px(12.5))
                .cursor(gpui::CursorStyle::PointingHand)
        };
        let card = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .max_w(px(CARD_MAX_W))
            .h(px(CARD_H))
            .pl(px(12.0))
            .pr(px(6.0))
            .rounded(px(theme.radius_md))
            .bg(rgba(theme.warning, 0.10))
            .border_1()
            .border_color(rgba(theme.warning, 0.30))
            .font_family(self.fonts.body.family.clone())
            .child(crate::icons::icon("history", 18.0, hsla(theme.warning)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .text_color(hsla(theme.text))
                    .child(self.recovery_text()),
            )
            .child(
                button("antheia-recovery-restore")
                    .bg(hsla(theme.accent))
                    .text_color(hsla(theme.accent_text))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .hover(|d| d.opacity(0.9))
                    .child("恢复")
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        editor.update(cx, |e, cx| e.restore_recovery(cx));
                    }),
            )
            .child(
                button("antheia-recovery-ignore")
                    .text_color(hsla(theme.text_muted))
                    .hover(|d| d.bg(hsla_alpha(theme.hover)))
                    .child("忽略")
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        ignore_editor.update(cx, |e, cx| e.dismiss_recovery(cx));
                    }),
            );
        div()
            .id("antheia-recovery")
            .h(px(RECOVERY_SLOT_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.0))
            .child(card)
            .with_animation("recovery-in", crate::motion::enter(), |d, t| d.opacity(t))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::age_label;

    #[test]
    fn draft_age_reads_naturally() {
        assert_eq!(age_label(1000, 1030), "刚才");
        assert_eq!(age_label(1000, 1000 + 5 * 60 + 9), "5 分钟前");
        assert_eq!(age_label(1000, 1000 + 3 * 3600), "3 小时前");
        assert_eq!(age_label(1000, 1000 + 2 * 86400 + 5), "2 天前");
        assert_eq!(age_label(2000, 1000), "刚才", "时钟回拨不出负数");
    }
}
