//! 行绘制：任务框、行装饰、run 背景、正文、缩进参考线与小字。

use super::*;

/// 勾选态方框里那个对勾的多边形顶点（六个点，顺时针）。
/// 合起来是个「⌐」形，用户的原话是「奇形怪状的图案」。对勾的关键是
/// 那一撇：先短促斜下，再一道长斜线挑上去，两段都有倾角。
/// 退让半个线宽，会留一个三角形缺口，画出来是断成两截的「✔」。
/// 要圆头得传 `LineCap::Round`，而 gpui 没有重导出 lyon 的这两个枚举。
/// 粗折线，转折处天然是尖的。
/// 三点齐平就又变回那个「⌐」。
pub(crate) fn check_path(bx: f32, by: f32, d: f32) -> [Point<Pixels>; 7] {
    // 线宽随字号缩放但夹住：太细糊成一根，太粗把方框填满
    let half = (d * 0.14).clamp(1.6, 2.6) / 2.0;
    let spine = [(0.26, 0.50), (0.43, 0.68), (0.76, 0.32)];
    // 单位法线 × 半线宽，折回比例空间（除以 d）—— 这样后面算出的点
    // 只需再乘回 d 就是像素坐标
    let norm = |a: (f32, f32), b: (f32, f32)| -> (f32, f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / len * half / d, dx / len * half / d)
    };
    let n0 = norm(spine[0], spine[1]);
    let n1 = norm(spine[1], spine[2]);
    // 转折处**外凸的一侧**用斜接（miter）交点，内凹的一侧用两个点。
    //
    // 角平分线方向是对的，但模长不对：两条边各偏移 `half` 时，真实交点
    // 在角平分线上的距离是 `half / sin(θ/2)`。直接取 `(n0+n1)/2` 会让
    // 转折点向内缩。
    //
    // 而**内凹侧不能取交点**：对勾的转折是凹角，两侧偏移线的交点落在
    // 尖角的另一侧，硬用同一个交点会让多边形自交，nonzero 填充在交叠
    // 处挖出空洞（`the_polygon_does_not_self_intersect` 抓到过这个）。
    // 内凹侧的正确形状是「两段各自偏移后的端点之间连一道直线」——
    // 多一个顶点，但绝不会自交。
    //
    // 对勾的脊线固定往哪边拐：y 轴向下，第一段朝右下、第二段朝右上，
    // 所以是**左转**（叉积 < 0）。方向是常量，不需要运行时判断。
    let u0 = {
        let (dx, dy) = (spine[1].0 - spine[0].0, spine[1].1 - spine[0].1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / len, dx / len)
    };
    let u1 = {
        let (dx, dy) = (spine[2].0 - spine[1].0, spine[2].1 - spine[1].1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / len, dx / len)
    };
    let denom = 1.0 + (u0.0 * u1.0 + u0.1 * u1.1);
    // 两段几乎共线时 denom → 0，miter 会飞到无穷远；夹一个下限
    let nm = if denom < 0.3 {
        ((u0.0 + u1.0) * 0.5, (u0.1 + u1.1) * 0.5)
    } else {
        (
            (u0.0 + u1.0) / denom * half / d,
            (u0.1 + u1.1) / denom * half / d,
        )
    };
    // 七个顶点，从起笔 +n 侧绕一圈回到起笔 -n 侧。
    //
    // 外凸侧在 **+n**（y 轴向下，脊线往上拐，法的 (-dy,dx) 朝下），
    // 内凹侧拆成两个点。取反的话 miter 交点会落到尖角另一侧，
    // 顶点绕行方向翻转、多边形自交。
    [
        (spine[0].0 + n0.0, spine[0].1 + n0.1), // 起笔 +n 侧
        (spine[1].0 + nm.0, spine[1].1 + nm.1), // 转折外凸（miter 交点）
        (spine[2].0 + n1.0, spine[2].1 + n1.1), // 收笔 +n 侧
        (spine[2].0 - n1.0, spine[2].1 - n1.1), // 收笔 -n 侧
        (spine[1].0 - n1.0, spine[1].1 - n1.1), // 转折内凹，收笔边一端
        (spine[1].0 - n0.0, spine[1].1 - n0.1), // 转折内凹，起笔边一端
        (spine[0].0 - n0.0, spine[0].1 - n0.1), // 起笔 -n 侧
    ]
    .map(|(fx, fy)| point(px(bx + d * fx), px(by + d * fy)))
}

pub(crate) fn task_bounds(box_: RowBox, font_size: f32) -> Bounds<Pixels> {
    let d = (font_size * 0.78).max(9.0);
    Bounds::new(
        point(
            px(box_.text_left - 6.0 - d),
            px(box_.y_top + box_.line_height / 2.0 - d * 0.62),
        ),
        size(px(d), px(d)),
    )
}

/// 行装饰（块底色、表格边框）。**只需要 `&mut Window`。**
/// 光标在那儿根本看不出来）。这正是「代码块内部没有光标」的原因。
pub(crate) fn paint_row_decorations(row: &PaintedRow, ctx: &PaintCtx, window: &mut Window) {
    let plan = &row.plan;
    let lh = px(row.box_.line_height);
    // 表格的底色与网格在 `table_paint` 里画。
    if row.is_table() {
        return;
    }
    let origin = point(px(row.box_.text_left), px(row.box_.y_top));

    // 连续底色由背景组绘制；分隔线即使文字被隐藏也必须画出来。
    for deco in &plan.decorations {
        match deco {
            Decoration::CodeLanguage(_)
            | Decoration::QuoteBackground
            | Decoration::CalloutBackground(_)
            | Decoration::CalloutTitle(_) => {}
            Decoration::HorizontalRule => {
                let y = origin.y + lh / 2.0;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(
                        point(origin.x, y),
                        size(px(row.box_.content_width), px(1.0)),
                    ),
                    corner_radii: Corners::all(px(0.0)),
                    background: hsla(ctx.theme.hr).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            Decoration::BlockBackground { radius } => {
                let _ = radius;
            }
            Decoration::MathBackground => {}
        }
    }
}

/// 可见文字的横向起点。普通行是 `text_left`，居中的数学块要往右挪。
/// 背景与字形共用这一个值，不让「底色画在哪」出现第二份算法。
pub(crate) fn row_text_x(row: &PaintedRow, centered: bool) -> Pixels {
    let mut x = row.box_.text_left;
    // 居中只服务**非激活**的公式 SVG（它按自身宽度居中显示）。
    // 激活态源码必须左对齐 —— 光标与选区都按 text_left 定位，
    // 居中会让源码文字和光标错开半段空白（用户报「源码行偏右」）。
    if centered
        && matches!(
            row.plan.decorations.first(),
            Some(Decoration::MathBackground)
        ) && let Some(line) = row.lines.first()
    {
        let slack = (row.box_.content_width - f32::from(line.width())).max(0.0);
        x += slack / 2.0;
    }
    px(x)
}

/// 运行级背景（`==高亮==`、行内代码底色）单独画在**选区之前**。
///
/// 早先它和字形一起在阶段 2 画，于是 `inline_code_bg` 这种不透明底色
/// 把阶段 1 的蓝色选区整块盖掉 —— 用户看到「明明选中了却没变蓝」。
/// 绘制顺序仍是「底色 → 选区 → 文字 → 光标」，这里只是把 run 背景
/// 归回底色层。
pub(crate) fn paint_run_backgrounds(row: &PaintedRow, window: &mut Window, cx: &mut App) {

    let lh = px(row.box_.line_height);
    let y = px(row.box_.y_top);
    if row.is_table() {
        // 与 `paint_table_row` 同一裁剪：宽表滚动后背景不许画到页边距。
        let clip = gpui::Bounds::new(
            point(px(row.box_.text_left), y),
            size(px(row.plan.content_width.max(0.0)), px(row.box_.height)),
        );
        window.paint_layer(clip, |window| {
            for cell in &row.cells {
                let Some(line) = cell.lines.first() else { continue };
                let _ = line.paint_background(
                    point(px(cell.text_x()), y),
                    lh,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        });
        return;
    }
    let Some(line) = row.lines.first() else { return };
    let _ = line.paint_background(
        point(row_text_x(row, row.media), y),
        lh,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// 行文字：标记 + 字形。需要 `&mut App`（gpui 的 paint 签名如此）。
pub(crate) fn paint_row_text(
    row: &PaintedRow,
    ctx: &PaintCtx,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    // **单行**高度，不是 `box_.height`（那是折行后的总高）。
    // 传给 gpui 的 `line_height` 是「一个视觉行有多高」，
    // 传总高的话折行的几行会按总高拉开，直接跑到别的行的位置上。
    let lh = px(row.box_.line_height);
    if let Some(language) = &row.language
        && let Some(line) = language.first()
    {
        let title = row
            .plan
            .decorations
            .iter()
            .any(|d| matches!(d, Decoration::CalloutTitle(_)));
        let x = row.box_.text_left
            + if title {
                0.0
            } else {
                (row.box_.content_width - f32::from(line.width())).max(0.0)
            };
        let _ = line.paint(
            point(px(x), origin.y),
            lh,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
    paint_indents(&row.plan, row.box_, ctx, origin, window, cx);
    // row.media = media 层是否画图（激活块/无图为 false）——
    // false 时不居中：源码行与光标都从 text_left 起步。
    let x = row_text_x(row, row.media);
    // 一个 WrappedLine 里装着所有折行的视觉行，paint 一次画完。
    // run 背景已在 `paint_run_backgrounds` 里画过（排在选区之前）。
    if let Some(line) = row.lines.first() {
        let _ = line.paint(point(x, origin.y), lh, TextAlign::Left, None, window, cx);
        paint_formulas(line, &row.formulas, point(x, origin.y), lh, window);
    }
}

pub(crate) fn paint_indents(
    plan: &LinePlan,
    box_: RowBox,
    ctx: &PaintCtx,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if plan.indents.is_empty() {
        return;
    }
    let lh = px(box_.line_height);
    let fs = plan.metrics.font_size;
    // 行首标记从**文字左边界**往左排开（文字已经在 box_.text_left，
    // 那里已经含了本行的缩进，所以每个标记再往左让出自身宽度）
    let x = f32::from(origin.x);
    let mid_y = origin.y + lh / 2.0;

    // ── 缩进参考线 ────────────────────────────────
    //
    // 先画线，再画标记 —— 标记是实心的，盖在线上才好看。
    //
    // 层级靠**列表标记的个数**数出来：`indents` 里每个 Bullet /
    // Ordered / Checkbox 代表一层嵌套。不用 `indent_px / list_indent`
    // 去推 —— 引用的缩进也算在 `indent_px` 里，除出来的层数会偏大。
    //
    // 每行各画自己那一段。相邻行位置相同，视觉上自然连成一条；
    // 中间空一行就断开 —— 那正是「这个列表结束了」该有的样子。
    if ctx.indent_guides {
        const GUIDE_W: f32 = 1.0;
        // 每层缩进的宽度。与 `LayoutParams::list_indent`（22px）一致，
        // 但用字号比例算，这样放大字号时参考线跟着走。
        let step = fs * 1.375;
        let color = gpui::Hsla {
            a: 0.35,
            ..hsla(ctx.theme.border)
        };
        let mut level = 0usize;
        for mark in &plan.indents {
            let is_list = matches!(
                mark,
                IndentMark::Bullet
                    | IndentMark::Ordered { .. }
                    | IndentMark::Checkbox { .. }
            );
            if !is_list {
                continue;
            }
            level += 1;
            // 第 n 层的竖线画在「文字左边往左 n 个缩进、再往右半格」
            // 的位置，正好落在该层标记的左侧外面一点。
            let cx0 = f32::from(origin.x) - step * level as f32 + step * 0.5;
            window.paint_quad(gpui::PaintQuad {
                bounds: Bounds::new(
                    point(px(cx0), origin.y),
                    size(px(GUIDE_W), lh),
                ),
                corner_radii: Corners::all(px(0.0)),
                background: color.into(),
                border_widths: gpui::Edges::all(px(0.0)),
                border_color: clear(),
                border_style: gpui::BorderStyle::Solid,
            });
        }
    }

    for mark in &plan.indents {
        match mark {
            IndentMark::FootnoteMark => {
                // 脚注定义行首：画一个上标小圆点 + 数字感的分隔。
                //
                // 用「小圆点」而不是「把 id 文字写在这里」：id 可能很长
                // （`[^long-note-name]`），写出来会把缩进撑爆。id 本身仍
                // 在正文里显示（跟在被裁掉的 `[^` 之后），所以信息不丢。
                let d = (fs * 0.22).max(2.5);
                let cx0 = x - 11.0 - d / 2.0;
                let cy0 = f32::from(mid_y) - fs * 0.30;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(point(px(cx0), px(cy0)), size(px(d), px(d))),
                    corner_radii: Corners::all(px(d / 2.0)),
                    background: hsla(ctx.theme.accent).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            IndentMark::QuoteBar => {
                // 引用竖线由连续背景组统一绘制，不能逐行截断。
            }
            IndentMark::Bullet => {
                let d = (fs * 0.30).max(3.0);
                let cx0 = x - 11.0 - d / 2.0;
                let cy0 = f32::from(mid_y) - d / 2.0 - fs * 0.08;
                window.paint_quad(gpui::PaintQuad {
                    bounds: Bounds::new(point(px(cx0), px(cy0)), size(px(d), px(d))),
                    corner_radii: Corners::all(px(d / 2.0)),
                    background: hsla(ctx.theme.accent_muted).into(),
                    border_widths: gpui::Edges::all(px(0.0)),
                    border_color: clear(),
                    border_style: gpui::BorderStyle::Solid,
                });
            }
            IndentMark::Ordered { text } => {
                let w = fs * text.chars().count() as f32 * 0.60;
                paint_small_text(
                    text,
                    point(px(x - 6.0 - w), px(x - 6.0 - w)),
                    mid_y,
                    fs * 0.86,
                    hsla(ctx.theme.text_muted),
                    &ctx.fonts.mono,
                    ctx,
                    window,
                    cx,
                );
            }
            IndentMark::Checkbox { checked } => {
                let d = (fs * 0.78).max(9.0);
                let bounds = task_bounds(box_, fs);
                let bx = f32::from(bounds.origin.x);
                let by = f32::from(bounds.origin.y);
                window.paint_quad(gpui::PaintQuad {
                    bounds,
                    corner_radii: Corners::all(px(3.0)),
                    background: if *checked {
                        hsla(ctx.theme.task_done).into()
                    } else {
                        clear().into()
                    },
                    border_widths: gpui::Edges::all(if *checked { px(0.0) } else { px(1.2) }),
                    border_color: if *checked {
                        clear()
                    } else {
                        hsla(ctx.theme.border_strong)
                    },
                    border_style: gpui::BorderStyle::Solid,
                });
                if *checked {
                    // 用**填充多边形**画真正的对勾，而不是拿两块水平圆角
                    // 矩形去拼。形状与取点见 `check_path`。
                    let pts = check_path(bx, by, d);
                    let mut b = PathBuilder::fill();
                    b.add_polygon(&pts, true);
                    if let Ok(path) = b.build() {
                        window.paint_path(path, hsla(ctx.theme.bg));
                    }
                }
            }
            IndentMark::HeadingMark(_) => {}
        }
    }
}

/// 画一小段短文本（列表编号）。走 gpui 自己的 shaping，字体度量与正文一致。
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_small_text(
    text: &str,
    origin: Point<Pixels>,
    center_y: Pixels,
    font_size: f32,
    color: Hsla,
    font: &gpui::Font,
    ctx: &PaintCtx,
    window: &mut Window,
    cx: &mut App,
) {
    let ts = window.text_system();
    let size_px = px(font_size);
    let line_height = size_px * 1.25;
    // 垂直居中：用真实 ascent/descent，而不是猜一个比例
    let font_id = ts.resolve_font(font);
    let ascent = ts.ascent(font_id, size_px);
    let descent = ts.descent(font_id, size_px);
    let top = center_y - (ascent + descent) / 2.0;

    // **shape 结果按 (文本, 字号位, 主题代, 字体代) 缓存**（BACKLOG 性能
    // 尾巴）。早先每帧对每个可见编号重新 shape —— 一屏有序列表就是
    // 30~50 次无缓存 shape/帧；编号只有几个字符且高度重复，命中后
    // 这里只剩 paint。颜色随主题走，主题代进键；模式与 `gutter_number`
    // 相同，各自独立缓存（颜色不同）。
    thread_local! {
        static CACHE: std::cell::RefCell<
            std::collections::HashMap<(String, u32, u32, u32), Rc<Vec<WrappedLine>>>,
        > = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let lines = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let key = (
            text.to_string(),
            font_size.to_bits(),
            ctx.theme_epoch,
            ctx.fonts.epoch,
        );
        if let Some(hit) = c.get(&key) {
            return hit.clone();
        }
        if c.len() > 128 {
            c.clear();
        }
        let runs = vec![TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let Ok(shaped) = ts.shape_text(
            SharedString::from(text.to_string()),
            size_px,
            &runs,
            None,
            None,
        ) else {
            return Rc::new(Vec::new());
        };
        let shaped: Rc<Vec<WrappedLine>> = Rc::new(shaped.into_iter().collect());
        c.insert(key, shaped.clone());
        shaped
    });
    for line in lines.iter() {
        let _ = line.paint(
            point(origin.x, top),
            line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

// ─────────────────────────────────────────────────────────────
//  选区与光标
// ─────────────────────────────────────────────────────────────
