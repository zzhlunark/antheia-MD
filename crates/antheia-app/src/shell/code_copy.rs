//! 排好的代码块（含 mermaid 图）右上角的复制按钮：悬停块时淡入，点一下复制代码（不含围栏与语言行；
//! 图复制源码），图标换成对勾约 1.2 秒再淡回。光标所在的块露出源码，不出按钮。

use std::sync::Arc;
use std::time::Instant;

use antheia_theme::motion::{COPY_FEEDBACK, FAST, MICRO};
use cpui::{Color, Place, Rect, Ui};

use super::Workbench;
use super::look::{hover, icon, motion, rgb};

/// 按钮边长、离块边缘的距离。
const SIZE: f32 = 24.0;
const INSET: f32 = 6.0;
/// 分栏预览里的块序号加上它，和左侧编辑器的区分开。
const PREVIEW: usize = 1 << 24;

/// 跨帧记着的：最近悬停的块（淡出时还画在原处），刚复制的块与时间。
#[derive(Clone, Default)]
struct State {
    last: Option<(Rect, Arc<str>, usize, Option<Rect>, Color)>,
    copied: Option<(usize, Instant)>,
}

/// 对勾此刻是否还该显示。
pub(crate) fn showing_check(copied: Option<(usize, Instant)>, block: usize, now: Instant) -> bool {
    copied.is_some_and(|(b, at)| b == block && now.saturating_duration_since(at) < COPY_FEEDBACK)
}

fn button_position(rect: Rect, label: Option<Rect>) -> (f32, f32) {
    let right = rect.x + rect.w - INSET - SIZE;
    let top = rect.y + INSET;
    let bottom = rect.y + rect.h - SIZE - 2.0;
    let label = label.filter(|label| label.y >= rect.y);
    let below_label = label.map(|label| label.y + label.h + 2.0);
    let y = below_label
        .filter(|&y| y <= bottom)
        .unwrap_or(top)
        .max(rect.y);
    let overlaps_label =
        y == top && label.is_some_and(|label| label.x < right + SIZE && label.x + label.w > right);
    let x = if overlaps_label {
        label.map_or(right, |label| (label.x - SIZE - 2.0).max(rect.x + INSET))
    } else {
        right
    };
    (x, y)
}

impl Workbench {
    /// `blocked`：菜单、弹层等打开时不出按钮。
    pub(super) fn code_copy(&mut self, ui: &mut Ui<'_>, blocked: bool) {
        let t = self.theme.clone();
        let spot = match ui.input().pointer {
            Some((x, y)) if !blocked && !self.welcome_visible() => {
                let tab = &self.tabs[self.active];
                tab.editor
                    .code_under(x, y)
                    .map(|s| (s.rect, s.text, s.block, s.label, s.fill))
                    .or_else(|| {
                        tab.preview
                            .as_ref()
                            .and_then(|p| p.code_under(x, y))
                            .map(|s| (s.rect, s.text, s.block + PREVIEW, s.label, s.fill))
                    })
            }
            _ => None,
        };
        let mut st = ui.local("code-copy", State::default);
        let on = spot.is_some();
        if let Some(s) = spot {
            st.last = Some(s);
        }
        // 进场 FAST，退场 MICRO。
        let k = ui.animate_with(
            "code-copy-k",
            if on { 1.0 } else { 0.0 },
            motion(if on { FAST } else { MICRO }),
        );
        let now = Instant::now();
        let Some((rect, text, block, label, fill)) = st.last.clone().filter(|_| k > 0.01) else {
            ui.local_mut("code-copy", State::default, |v| *v = st);
            return;
        };
        let check = showing_check(st.copied, block, now);
        if check && let Some((_, at)) = st.copied {
            ui.request_repaint_after(
                COPY_FEEDBACK.saturating_sub(now.saturating_duration_since(at)),
            );
        }
        let c = ui.animate_with(
            ("code-copy-check", block),
            if check { 1.0 } else { 0.0 },
            motion(if check { FAST } else { MICRO }),
        );
        // 块的上沿滚出视口时按钮贴着视口上沿，块太矮时不出界。
        let (x, y) = button_position(rect, label);
        let h = hover(&t);
        let h = fill.mix(h.alpha(1.0), h.a);
        let (r, _) = ui.overlay(Place::At(x, y)).children_with_response(|ui| {
            let (_, response) = ui
                .stack()
                .size(SIZE, SIZE)
                .rounded(5)
                .bg(fill)
                .border(1, rgb(t.code_border))
                .opacity(k)
                .hover(move |s| s.bg(h))
                .children_with_response(|ui| {
                    ui.row().size(SIZE, SIZE).center().children(|ui| {
                        ui.glyph(icon("copy"), 13.0, rgb(t.text_muted).alpha(1.0 - c));
                    });
                    ui.row().size(SIZE, SIZE).center().children(|ui| {
                        ui.glyph(icon("check"), 13.0, rgb(t.success).alpha(c));
                    });
                });
            response
        });
        super::tip::tip(&r, "复制代码");
        if r.clicked() {
            ui.copy_text(&text);
            st.copied = Some((block, now));
            ui.request_repaint();
        }
        ui.local_mut("code-copy", State::default, |v| *v = st);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_view::api::CodeSpot;
    use cpui::{Context, Offscreen};
    use std::time::Duration;

    fn test_workbench() -> (Workbench, Context, Offscreen, String) {
        let text =
            "Intro\n\n```rust\nfn main() {}\n```\n\n```mermaid\ngraph TD\nA-->B\n```\n".to_string();
        let mut workbench = Workbench::new(Vec::new());
        workbench.editor_mut().set_text(&text);
        workbench.editor_mut().mark_saved();
        workbench.settings.autosave = false;
        workbench.settings.check_updates = false;
        let mut target = Offscreen::new(1000.0, 800.0, 1.0).expect("create offscreen target");
        let mut context = Context::new(super::super::look::ui_theme(&workbench.theme, 16.0));
        context.frame(&mut target, &mut workbench);
        (workbench, context, target, text)
    }

    fn find_code(workbench: &Workbench, starts_with: &str) -> (usize, CodeSpot) {
        for y in (0..800).step_by(2) {
            if let Some(spot) = workbench.editor().code_under(500.0, y as f32)
                && spot.text.starts_with(starts_with)
            {
                return (y, spot);
            }
        }
        panic!("could not find code beginning with {starts_with:?}");
    }

    fn click_copy(
        workbench: &mut Workbench,
        context: &mut Context,
        target: &mut Offscreen,
        spot: &CodeSpot,
    ) -> Option<String> {
        let (x, y) = button_position(spot.rect, spot.label);
        let (x, y) = (x + SIZE / 2.0, y + SIZE / 2.0);
        context.input.pointer = Some((x, y));
        for _ in 0..20 {
            context.frame(target, workbench);
            std::thread::sleep(Duration::from_millis(10));
        }
        context.input.pressed = true;
        context.input.down = true;
        context.frame(target, workbench);
        context.input.pressed = false;
        context.input.down = false;
        context.input.released = true;
        context.frame(target, workbench).clipboard
    }

    #[test]
    fn copy_button_copies_code_and_mermaid_without_editing_document() {
        let (mut workbench, mut context, mut target, original) = test_workbench();

        let (_, rust) = find_code(&workbench, "fn main()");
        assert_eq!(
            click_copy(&mut workbench, &mut context, &mut target, &rust).as_deref(),
            Some("fn main() {}")
        );
        assert_eq!(workbench.editor().text(), original);

        let (_, mermaid) = find_code(&workbench, "graph TD");
        assert_eq!(
            click_copy(&mut workbench, &mut context, &mut target, &mermaid).as_deref(),
            Some("graph TD\nA-->B")
        );
        assert_eq!(workbench.editor().text(), original);
    }

    #[test]
    fn check_shows_only_for_the_copied_block_and_expires() {
        let t0 = Instant::now();
        let copied = Some((3, t0));
        assert!(showing_check(copied, 3, t0));
        assert!(!showing_check(copied, 4, t0));
        assert!(!showing_check(copied, 3, t0 + COPY_FEEDBACK));
        assert!(!showing_check(None, 3, t0));
    }

    #[test]
    fn copy_button_moves_clear_of_the_language_label() {
        let block = Rect::new(100.0, 200.0, 600.0, 52.0);
        let label = Rect::new(650.0, 204.0, 40.0, 20.0);
        let (x, y) = button_position(block, Some(label));
        assert!(
            x + SIZE <= label.x
                || x >= label.x + label.w
                || y + SIZE <= label.y
                || y >= label.y + label.h
        );
        assert!(block.contains(x, y));

        let tall = Rect::new(100.0, 200.0, 600.0, 120.0);
        let (x, y) = button_position(tall, Some(label));
        assert!(y >= label.y + label.h);
        assert!(tall.contains(x, y));
    }
}
