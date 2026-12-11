//! 自研的小控件：图标按钮、开关、分段选择、分隔线。外观全部取设计令牌。

use antheia_theme::Theme;
use cpui::{Response, Ui};

use super::look::{hover, icon, rgb, selected_bg};

/// 图标按钮：方形、圆角、悬停淡底；`on` 时强调色加选中底。返回响应（`clicked()` 判断点击）。
pub(crate) fn icon_button(ui: &mut Ui<'_>, t: &Theme, name: &str, tip: &str, size: f32, on: bool) -> Response {
    let color = if on { rgb(t.accent) } else { rgb(t.text_muted) };
    let (h, sel) = (hover(t), selected_bg(t));
    let glyph = (size * 0.56).round().max(12.0);
    let (_, r) = ui
        .row()
        .size(size, size)
        .center()
        .rounded(5)
        .when(on, |c| c.bg(sel))
        .hover(move |s| s.bg(h))
        // 按下时底色更深一点，松开回到悬停色（过渡由 cpui 的悬停动效带）。
        .active(move |s| s.bg(sel))
        .children_with_response(|ui| {
            ui.glyph(icon(name), glyph, color);
        });
    super::tip::tip(&r, tip);
    r
}

/// 指针在 `r` 的范围里（含它的子控件上）。`hovered()` 只认最上层那个控件，悬停在子项上时
/// 容器自己并不算悬停，用来判断「点在浮层外」会把点在里面的也当成外面。
pub(crate) fn over(ui: &Ui<'_>, r: &Response) -> bool {
    ui.input().pointer.is_some_and(|(x, y)| r.rect().contains(x, y))
}

/// 竖分隔线。
pub(crate) fn vsep(ui: &mut Ui<'_>, t: &Theme) {
    ui.row().px(5).children(|ui| {
        ui.row().size(1, 16).bg(rgb(t.border)).children(|_| {});
    });
}

/// 开关：轨道 34×20，旋钮 16，滑动有缓动。返回是否被点了。
pub(crate) fn switch(ui: &mut Ui<'_>, t: &Theme, key: &str, on: bool) -> bool {
    let k = toggle(ui, ("switch", key), on, antheia_theme::motion::FAST);
    let track = rgb(t.border_strong).mix(rgb(t.accent), k);
    let knob = rgb(t.bg);
    let (_, r) = ui.stack().size(34, 20).rounded_full().bg(track).children_with_response(|ui| {
        ui.row().size(16, 16).rounded_full().bg(knob).shadow_sm().offset(2.0 + 14.0 * k, 2.0).children(|_| {});
    });
    r.clicked()
}

/// 分段选择：白底小块滑到当前项，强调色字。返回被点中的值。
pub(crate) fn segmented<T: Copy + PartialEq>(ui: &mut Ui<'_>, t: &Theme, options: &[(T, &str)], current: T) -> Option<T> {
    const GAP: f32 = 2.0;
    let mut picked = None;
    let (h, bg, accent, muted) = (selected_bg(t), rgb(t.bg), rgb(t.accent), rgb(t.text_muted));
    // 每段按字数定宽，滑块才知道往哪滑。
    let widths: Vec<f32> = options.iter().map(|(_, l)| l.chars().map(|c| if c.is_ascii() { 7.0 } else { 12.5 }).sum::<f32>() + 20.0).collect();
    let at = options.iter().position(|(v, _)| *v == current).unwrap_or(0);
    let key: String = options.iter().map(|(_, l)| *l).collect();
    let target: f32 = widths[..at].iter().map(|w| w + GAP).sum();
    let slide = super::look::motion(antheia_theme::motion::BASE);
    let x = ui.animate_with(("seg", key.as_str()), target / 400.0, slide) * 400.0;
    let pill_w = ui.animate_with(("seg-w", key.as_str()), widths[at] / 200.0, slide) * 200.0;
    let total: f32 = widths.iter().sum::<f32>() + GAP * (widths.len().saturating_sub(1)) as f32;
    ui.stack().w(total + 4.0).h(28).p(2).rounded(7).bg(hover(t)).children(|ui| {
        ui.row().w(pill_w).h(24).rounded(5).bg(bg).shadow_sm().offset(x, 0).children(|_| {});
        ui.row().gap(GAP).children(|ui| {
            for (i, &(value, label)) in options.iter().enumerate() {
                let on = value == current;
                let (_, r) = ui
                    .row()
                    .w(widths[i])
                    .h(24)
                    .center()
                    .rounded(5)
                    .hover(move |s| if on { s } else { s.bg(h.alpha(h.a * 0.6)) })
                    .children_with_response(|ui| {
                        ui.text(label).text_size(12.5).text_color(if on { accent } else { muted });
                    });
                if r.clicked() {
                    picked = Some(value);
                }
            }
        });
    });
    picked
}

thread_local! {
    /// 描述过的帧数：进场动画按「上一帧还在不在」判断是不是刚出现。
    static FRAME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// 每次描述界面前调用一次。
pub(crate) fn next_frame() {
    FRAME.with(|f| f.set(f.get() + 1));
}

/// 进场进度 0→1：浮层刚出现时从 0 起缓动到 1。
///
/// cpui 的 `animate` 对新键直接给出目标值，没有进场；这里记下上一次描述它的帧，上一帧还在就
/// 接着走，中间断过（关掉又打开）才从 0 重来。不看时间：局部重绘时空闲期间本来就不出帧，
/// 按时间判断会让动画在下一次重绘时重放一遍，看起来就是闪。
pub(crate) fn appear<K: std::hash::Hash + Clone>(ui: &mut Ui<'_>, key: K) -> f32 {
    let frame = FRAME.with(|f| f.get());
    let last = ui.local(("appear-seen", key.clone()), || 0u64);
    ui.local_mut(("appear-seen", key.clone()), || 0, |v| *v = frame);
    let fresh = last + 1 < frame;
    let enter = super::look::motion(antheia_theme::motion::FAST);
    if fresh {
        ui.animate_with(("appear", key.clone()), 0.0, enter);
        // 先落到 0，再朝 1 走。
        ui.request_repaint();
        return ui.animate_with(("appear", key), 0.0, enter);
    }
    ui.animate_with(("appear", key), 1.0, enter)
}

/// [`appear`] 的退场：用进场的 2/3 时长落回 0。
pub(crate) fn disappear<K: std::hash::Hash>(ui: &mut Ui<'_>, key: K) -> f32 {
    use antheia_theme::motion::{exit, FAST};
    ui.animate_with(("appear", key), 0.0, super::look::motion(exit(FAST)))
}

/// 开合进度 0..=1：打开按 `enter` 缓出，关上用它的 2/3；减少动效时直接到位。
pub(crate) fn toggle(ui: &mut Ui<'_>, key: impl std::hash::Hash, on: bool, enter: std::time::Duration) -> f32 {
    let d = if on { enter } else { antheia_theme::motion::exit(enter) };
    ui.animate_with(key, if on { 1.0 } else { 0.0 }, super::look::motion(d))
}
