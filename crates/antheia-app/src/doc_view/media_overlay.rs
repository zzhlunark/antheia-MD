//! 媒体覆盖层：图片缩放手柄与裁剪遮罩。

use super::*;

/// 图片右下角的拖拽手柄。
/// 八倍而「拖大拖小」这一个手势已经够用。真需要锁定比例再加。
/// 而图片内容是不可预测的，必须自带底色保证手柄永远可见。
/// 裁剪遮罩：暗化裁剪框之外的部分，亮框 + 右下把手标出裁剪范围。
/// 工具栏里，那里是普通 gpui 控件，不用手排字形。
/// 裁剪遮罩（F-07）：暗化裁剪框之外的部分，亮框 + 右下把手标出范围。
/// 工具栏里，那里是普通 gpui 控件，不用手排字形。
/// accent 在亮暗两种外观下都够亮、够显眼。
pub(crate) fn paint_crop_overlay(
    e: &crate::editor::Editor,
    image_bounds: gpui::Bounds<Pixels>,
    window: &mut Window,
) {
    let Some(c) = e.image_crop.as_ref() else { return };
    let Some((vx, vy, vw, _vh)) = e.image_crop_view() else { return };
    let scale = vw / c.img_w as f32;
    let accent = crate::theme_bridge::hsla(antheia_theme::DARK.accent);
    let dim = crate::theme_bridge::rgba(antheia_theme::DARK.bg, 0.62);

    let quad = |window: &mut Window, b: gpui::Bounds<Pixels>, bg: gpui::Hsla| {
        window.paint_quad(gpui::PaintQuad {
            bounds: b,
            corner_radii: gpui::Corners::all(px(0.0)),
            background: bg.into(),
            border_widths: gpui::Edges::all(px(0.0)),
            border_color: clear(),
            border_style: gpui::BorderStyle::Solid,
        });
    };

    // 框的四角（窗口坐标）
    let (x0, y0) = crate::image_crop::img_to_win(c.rect.x, c.rect.y, vx, vy, scale);
    let (x1, y1) = crate::image_crop::img_to_win(
        c.rect.x + c.rect.w,
        c.rect.y + c.rect.h,
        vx,
        vy,
        scale,
    );
    let (img_l, img_t) = (f32::from(image_bounds.origin.x), f32::from(image_bounds.origin.y));
    let (img_r, img_b) = (img_l + f32::from(image_bounds.size.width), img_t + f32::from(image_bounds.size.height));

    // 框外四块：上、下、左、右（都夹在图片显示区内）
    let top_h = (y0 - img_t).max(0.0);
    if top_h > 0.0 {
        quad(window, Bounds::new(point(px(vx), px(vy)), size(px(vw), px(top_h))), dim);
    }
    let bottom_top = y1.clamp(img_t, img_b);
    let bottom_h = (img_b - bottom_top).max(0.0);
    if bottom_h > 0.0 {
        quad(window, Bounds::new(point(px(vx), px(bottom_top)), size(px(vw), px(bottom_h))), dim);
    }
    let mid_top = y0.clamp(img_t, img_b);
    let mid_h = (y1.clamp(img_t, img_b) - mid_top).max(0.0);
    let left_w = (x0 - img_l).max(0.0);
    if left_w > 0.0 && mid_h > 0.0 {
        quad(window, Bounds::new(point(px(img_l), px(mid_top)), size(px(left_w), px(mid_h))), dim);
    }
    let right_left = x1.clamp(img_l, img_r);
    let right_w = (img_r - right_left).max(0.0);
    if right_w > 0.0 && mid_h > 0.0 {
        quad(window, Bounds::new(point(px(right_left), px(mid_top)), size(px(right_w), px(mid_h))), dim);
    }

    // 亮框边线（1px 四条）
    let line = 1.0f32;
    quad(window, Bounds::new(point(px(x0), px(y0)), size(px((x1 - x0).max(line)), px(line))), accent);
    quad(window, Bounds::new(point(px(x0), px(y1 - line)), size(px((x1 - x0).max(line)), px(line))), accent);
    quad(window, Bounds::new(point(px(x0), px(y0)), size(px(line), px((y1 - y0).max(line)))), accent);
    quad(window, Bounds::new(point(px(x1 - line), px(y0)), size(px(line), px((y1 - y0).max(line)))), accent);

    // 右下把手（与缩放柄同款视觉：小方块）
    let h = crate::image_resize::HANDLE_SIZE;
    quad(
        window,
        Bounds::new(point(px(x1 - h / 2.0), px(y1 - h / 2.0)), size(px(h), px(h))),
        accent,
    );
}

pub(crate) fn paint_image_handle(bounds: Bounds<Pixels>, ctx: &PaintCtx, window: &mut Window) {
    // 注意：**不能**把局部变量叫 `size`，gpui 的 `size()` 函数会被遮住
    let n = crate::image_resize::HANDLE_SIZE;
    let x = f32::from(bounds.origin.x) + f32::from(bounds.size.width) - n * 0.5;
    let y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) - n * 0.5;
    // 外圈：主题底色，把图片内容挡住
    window.paint_quad(gpui::PaintQuad {
        bounds: Bounds::new(point(px(x), px(y)), size(px(n), px(n))),
        corner_radii: Corners::all(px(2.0)),
        background: hsla(ctx.theme.surface).into(),
        border_widths: gpui::Edges::all(px(1.0)),
        border_color: hsla(ctx.theme.border),
        border_style: gpui::BorderStyle::Solid,
    });
    // 内芯：强调色，一眼看到「这里可以拖」
    let inner = n * 0.42;
    let pad = (n - inner) * 0.5;
    window.paint_quad(gpui::PaintQuad {
        bounds: Bounds::new(
            point(px(x + pad), px(y + pad)),
            size(px(inner), px(inner)),
        ),
        corner_radii: Corners::all(px(1.0)),
        background: hsla(ctx.theme.accent).into(),
        border_widths: gpui::Edges::all(px(0.0)),
        border_color: clear(),
        border_style: gpui::BorderStyle::Solid,
    });
}
