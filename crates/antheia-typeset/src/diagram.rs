//! mermaid 图的布局与绘制；解析见 `antheia_md::mermaid`。
//!
//! 配色由预览的背景色和正文颜色按比例混合得出（见 `Look`）。流程图采用分层布局：去除环后按最长
//! 路径分层，跨层的连线插入虚节点，连线文字占用其中一个虚节点；逐层按邻居的平均位置排序以减少
//! 交叉，再按邻居对齐确定横坐标。时序图、饼图见子模块。坐标单位均为逻辑像素。

use antheia_md::mermaid::{self, Diagram, Dir, Edge, Flow, Head, Line, Shape};
use antheia_md::{Align, Inline, Run, Style};
use crate::geom::{Color, FontKind, Rect, Stroke};

use super::math::polyline;
use super::memo::Piece;
use super::{Cx, Env, Flow as Laid, Item, Para};
use crate::geom::rounded_outline;

mod class;
mod gantt;
mod git;
mod mindmap;
mod pie;
mod rank;
mod sequence;
mod square;

use rank::{Plan, Route, layout};
use square::{Ports, square_routes};

/// 流程图宽于可用宽度时，节点与连线文字的折行宽度相对原宽度的比例。
///
/// 先按该比例折行重排，仍然过宽才缩小字号：多折一行对可读性的影响小于整体缩小字号。取自
/// 调参：0.7 时常见的横向架构图宽度可减少约四分之一，节点高度增加不超过一行。
const NARROW_WRAP: f32 = 0.7;

/// 连线的线宽（逻辑像素）：不随缩小的字号变细，图缩小后线条仍保持清晰。
const EDGE_WIDTH: f32 = 1.25;
/// 粗连线（`==>`）的线宽（逻辑像素），为普通连线的 2 倍。
const EDGE_THICK: f32 = 2.5;

/// 图中文字的字号与正文字号之比：正文 16 逻辑像素时为 14 逻辑像素。
const TEXT_RATIO: f32 = 0.875;

/// 高于上限（`Cx::tall`）的图字号缩小的下限，为默认字号的比例。
const TALL_MIN_SCALE: f32 = 0.6;
/// 收起的图底部渐隐的高度（逻辑像素）。
const FADE: f32 = 48.0;
/// 渐隐的层数。
const FADE_STEPS: usize = 12;
/// 「展开全部」「收起」一行的高度（逻辑像素）。
const TOGGLE_ROW: f32 = 40.0;

/// 解析一张图；无法识别或不支持绘制的图返回 `None`。
fn supported(source: &str) -> Option<Diagram> {
    mermaid::parse(source).filter(|d| !matches!(d, Diagram::Unsupported(_)))
}

/// 节点矩形的圆角半径（逻辑像素）。
const NODE_RADIUS: f32 = 4.0;
/// 圆角矩形节点（`(…)`）的圆角半径（逻辑像素）。
const ROUND_RADIUS: f32 = 10.0;
/// 子图框的圆角半径（逻辑像素）。
const GROUP_RADIUS: f32 = 8.0;
/// 时序图注释框的基准色（琥珀色），与预览背景色混合后得到注释框的填充色和边框色。
const NOTE_TINT: Color = Color::hex(0xe8b339);

/// 饼图各块、思维导图各分支、Git 提交图各分支的颜色（`0xRRGGBB`），按顺序轮流使用，共 10 种，
/// 更多时从头重复。色值取自 mermaid 默认主题。
const PALETTE: [u32; 10] = [
    0x4e79a7, 0xf28e2b, 0xe15759, 0x76b7b2, 0x59a14f, 0xedc948, 0xb07aa1, 0xff9da7, 0x9c755f,
    0xbab0ac,
];

/// 第 `k` 种轮流使用的颜色，见 [`PALETTE`]。
fn palette(k: usize) -> Color {
    Color::hex(PALETTE[k % PALETTE.len()])
}

/// 图的配色。
///
/// 各颜色由预览的背景色和正文颜色按比例混合得出，不另设色板：深浅主题使用同一组比例，图与
/// 正文的明暗、色调保持一致；子图标题使用强调色。
#[derive(Clone, Copy)]
pub(crate) struct Look {
    /// 节点上的文字颜色。
    text: Color,
    /// 连线上的文字颜色：比节点上的文字浅，区分连线说明与节点内容的主次。
    soft_text: Color,
    /// 节点的填充色。
    fill: Color,
    /// 节点的边框色。
    border: Color,
    /// 连线和箭头的颜色。
    line: Color,
    /// 子图外的连线文字的底色，即预览的背景色；穿过文字的连线在文字处被底色遮住。
    ///
    /// 子图内的连线文字使用子图的填充色 `group_fill`。
    label_bg: Color,
    /// 子图框的填充色；不透明，子图内连线文字的底色与之相同。
    group_fill: Color,
    /// 子图框的边框色。
    group_border: Color,
    /// 子图标题的颜色。
    title: Color,
    /// 时序图注释框的填充色。
    note_fill: Color,
    /// 时序图注释框的边框色。
    note_border: Color,
    /// 类图、实体关系图方框标题栏的填充色，比节点的填充色略深。
    head: Color,
    /// 是否为深色主题：图中按色相区分的颜色（分支、任务状态）与背景混合时据此调整比例。
    dark: bool,
}

impl Look {
    /// 由预览的背景色 `page`、正文颜色 `text`、强调色 `accent` 生成一组颜色；`dark` 表示深色主题。
    ///
    /// 混合比例取自调参：节点底色略深于背景，边框、连线依次加深；深色主题下同样比例的节点底色
    /// 与背景几乎无法区分，因此节点底色和子图填充色混入更多正文颜色。
    fn new(text: Color, page: Color, accent: Color, dark: bool) -> Look {
        let ink = |t: f32| mix(page, text, t);
        Look {
            text,
            soft_text: ink(0.72),
            fill: ink(if dark { 0.07 } else { 0.045 }),
            border: ink(0.2),
            line: ink(0.48),
            label_bg: page,
            group_fill: ink(if dark { 0.03 } else { 0.018 }),
            group_border: ink(0.14),
            title: accent,
            note_fill: mix(page, NOTE_TINT, if dark { 0.16 } else { 0.2 }),
            note_border: mix(page, NOTE_TINT, 0.55),
            head: ink(if dark { 0.13 } else { 0.09 }),
            dark,
        }
    }
}

impl Look {
    /// 连线文字的底色：文字在子图内时为子图的填充色，否则为预览的背景色。
    fn behind(&self, route: &Route) -> Color {
        if route.group.is_some() {
            self.group_fill
        } else {
            self.label_bg
        }
    }
}

/// 返回 `a` 与 `b` 按 `t`（0–1，0 为 `a`）线性混合的不透明颜色。
fn mix(a: Color, b: Color, t: f32) -> Color {
    let at = |x: f32, y: f32| x + (y - x) * t;
    Color {
        r: at(a.r, b.r),
        g: at(a.g, b.g),
        b: at(a.b, b.b),
        a: 1.0,
    }
}

/// 排好的一段图里的文字：单独排好的段和它的宽高（逻辑像素）。
pub(crate) struct Label {
    /// 单独排好的这一段（坐标从 0 起）。
    piece: Piece,
    /// 段的宽度（逻辑像素）。
    w: f32,
    /// 段的高度（逻辑像素）。
    h: f32,
}

/// 返回图的源码哈希，用于开合标识（见 `Cx::toggle_id`）。
fn tall_id(source: &str) -> u64 {
    use std::hash::Hash;
    super::memo::key(|h| ("mermaid-tall", source).hash(h))
}

impl Cx<'_, '_> {
    /// 排一张 mermaid 图，左上角在 `(x, y)`、最宽 `width`（逻辑像素），水平居中。
    ///
    /// 认不出、不会画的图返回 `None`（按代码块显示）。
    pub(crate) fn diagram(
        &mut self,
        source: &str,
        x: f32,
        y: f32,
        width: f32,
        env: Env,
        out: &mut Vec<Item>,
    ) -> Option<Laid> {
        let diagram = supported(source)?;
        let look = self.look(env);
        let (text_len, chars) = (self.text.len(), self.chars);
        let mut size = self.base * TEXT_RATIO;
        let mut wrap = 1.0;
        let mut items = Vec::new();
        // 图宽于可用宽度时，先按 `NARROW_WRAP` 折窄文字重排，仍然过宽再按超出的比例缩小字号
        // 重排；折行不随字号严格按比例变化，一次缩小后可能仍然过宽。宽度按实际绘制范围计算，
        // 子图、连线避让处使图左侧留出的空白在放置时去掉。
        let mut bounds = (0.0, 0.0);
        let mut h = 0.0;
        // 最多折窄 1 次、缩小字号 5 次：通常 1 至 2 次即可放下；5 次后仍然过宽时不再缩小，超出的
        // 部分按原样绘制，避免字号缩小到无法辨认。
        for _ in 0..6 {
            items.clear();
            self.text.truncate(text_len);
            self.chars = chars;
            (bounds, h) = self.diagram_pass(&diagram, size, wrap, look, &mut items);
            let w = bounds.1 - bounds.0;
            if w <= width {
                break;
            }
            if wrap > NARROW_WRAP
                && matches!(
                    diagram,
                    Diagram::Flow(_) | Diagram::Class(_) | Diagram::Er(_)
                )
            {
                wrap = NARROW_WRAP;
                continue;
            }
            let next = size * width / w * 0.98;
            if next >= size {
                break;
            }
            size = next;
        }
        // 缩到下限以内能放下时缩小字号，否则保持字号并收起。
        let id = self.toggle_id(tall_id(source));
        let open = self.toggled.contains(&id);
        let tall = self.tall;
        let floor = self.base * TEXT_RATIO * TALL_MIN_SCALE;
        let shrink = h > tall && size * tall / h * 0.98 >= floor;
        for _ in 0..4 {
            if !shrink || h <= tall || size <= floor {
                break;
            }
            size = (size * tall / h * 0.98).max(floor);
            items.clear();
            self.text.truncate(text_len);
            self.chars = chars;
            (bounds, h) = self.diagram_pass(&diagram, size, wrap, look, &mut items);
        }
        let clipped = !open && h > tall;
        let toggle = h > tall;
        let w = bounds.1 - bounds.0;
        let dx = x + ((width - w) / 2.0).max(0.0) - bounds.0;
        // 收起时只保留完全位于截断线以上的项。
        let keep = |item: &Item| !clipped || item.span_y().1 <= tall;
        out.extend(
            items
                .iter()
                .filter(|i| keep(i))
                .map(|item| item.moved(dx, y, 0)),
        );
        let h = if clipped { tall } else { h };
        if clipped {
            let band = FADE / FADE_STEPS as f32;
            for k in 0..FADE_STEPS {
                let alpha = (k + 1) as f32 / FADE_STEPS as f32;
                let top = y + h - FADE + band * k as f32;
                out.push(Item::Fill {
                    rect: Rect::new(x, top, width, band + 0.5),
                    color: self.surface.alpha(alpha),
                    radius: 0.0,
                });
            }
        }
        let h = if toggle {
            let label = match clipped {
                true => "展开",
                false => "收起",
            };
            // 开合按钮：文字和指向展开方向的箭头。
            let size = self.base * 0.8125;
            let text_w = self.frame.measure(FontKind::Prose, size, label);
            let (arrow, gap, pad) = (size * 0.32, size * 0.4, size * 0.9);
            let pill_w = (pad * 2.0 + text_w + gap + arrow * 2.0).round();
            let pill_h = (size * 1.9).round();
            let row_y = y + h + (TOGGLE_ROW - pill_h) / 2.0;
            let pill = Rect::new(
                (x + (width - pill_w) / 2.0).round(),
                row_y.round(),
                pill_w,
                pill_h,
            );
            out.push(Item::Fill {
                rect: pill,
                color: self.colors.code_block,
                radius: pill_h / 2.0,
            });
            let color = self.colors.muted;
            out.push(Item::Text {
                x: pill.x + pad,
                baseline: pill.y + pill_h / 2.0 + size * 0.35,
                text: label.into(),
                font: FontKind::Prose,
                faux: Default::default(),
                size,
                color,
                span: None,
            });
            let (ax, ay) = (pill.x + pad + text_w + gap + arrow, pill.y + pill_h / 2.0);
            let dy = if clipped { arrow * 0.5 } else { -arrow * 0.5 };
            out.push(Item::Path {
                rect: Rect::new(ax - arrow, ay - arrow, arrow * 2.0, arrow * 2.0),
                strokes: std::sync::Arc::from([
                    Stroke::Line(ax - arrow, ay - dy, ax, ay + dy),
                    Stroke::Line(ax, ay + dy, ax + arrow, ay - dy),
                ]),
                width: 1.3,
                color,
            });
            out.push(Item::Link {
                rect: pill,
                url: format!("{}{id:x}", super::DETAILS).into(),
            });
            h + TOGGLE_ROW
        } else {
            h
        };
        // 记录图所在的一栏：鼠标悬停时，栏的右上角显示全屏按钮和复制源码按钮。
        out.push(Item::Code {
            rect: Rect::new(x, y, width.max(w), h),
            text: source.into(),
            diagram: true,
        });
        self.end_paragraph();
        Some(Laid {
            height: h,
            first_baseline: None,
        })
    }

    /// 为全屏查看排版一张图：字号为正文中图的默认字号的 `zoom` 倍，`narrow` 为真时按
    /// `NARROW_WRAP` 折窄文字，不再缩小字号。
    ///
    /// 返回各项（左上角在原点）和宽高（逻辑像素）；无法识别或不支持绘制的图返回 `None`。
    pub fn diagram_alone(
        &mut self,
        source: &str,
        zoom: f32,
        narrow: bool,
        env: Env,
    ) -> Option<(Vec<Item>, f32, f32)> {
        let diagram = supported(source)?;
        let look = self.look(env);
        let mut items = Vec::new();
        let size = self.base * TEXT_RATIO * zoom;
        let wrap = if narrow { NARROW_WRAP } else { 1.0 };
        let ((left, right), h) = self.diagram_pass(&diagram, size, wrap, look, &mut items);
        let items = items.iter().map(|item| item.moved(-left, 0.0, 0)).collect();
        Some((items, right - left, h))
    }

    /// 按字号 `size`、折行比例 `wrap` 排版一次，各项写入 `items`；返回实际绘制的左右边界和
    /// 高度（逻辑像素）。
    fn diagram_pass(
        &mut self,
        diagram: &Diagram,
        size: f32,
        wrap: f32,
        look: Look,
        items: &mut Vec<Item>,
    ) -> ((f32, f32), f32) {
        let laid = match diagram {
            Diagram::Flow(flow) => self.flowchart(flow, size, wrap, look, items),
            Diagram::Sequence(seq) => self.sequence(seq, size, look, items),
            Diagram::Pie(pie) => self.pie(pie, size, look, items),
            Diagram::Class(class) => self.class(class, size, wrap, look, items),
            Diagram::Er(er) => self.er(er, size, wrap, look, items),
            Diagram::Mindmap(map) => self.mindmap(map, size, look, items),
            Diagram::Git(git) => self.git(git, size, look, items),
            Diagram::Gantt(gantt) => self.gantt(gantt, size, look, items),
            Diagram::Unsupported(_) => (0.0, 0.0),
        };
        let bounds = items
            .iter()
            .map(Item::span_x)
            .fold((f32::MAX, f32::MIN), |(a, b), (l, r)| (a.min(l), b.max(r)));
        let bounds = if bounds.0 > bounds.1 {
            (0.0, laid.0)
        } else {
            bounds
        };
        (bounds, laid.1)
    }

    /// 由正文颜色 `env.color` 和当前配色生成图的颜色。
    fn look(&self, env: Env) -> Look {
        Look::new(env.color, self.surface, self.accent, self.dark)
    }

    /// 单独排一段图里的文字（`\n` 分行），字号 `size`，最宽 `max`，各行居中。
    fn label(&mut self, text: &str, size: f32, color: Color, max: f32) -> Label {
        self.styled_label(text, size, color, max, false)
    }

    /// 同 [`Cx::label`]，`bold` 为真时使用粗体。
    fn styled_label(&mut self, text: &str, size: f32, color: Color, max: f32, bold: bool) -> Label {
        let para = Para {
            size,
            bold,
            color,
            line: 1.35,
            align: Align::Center,
        };
        let inline = Inline {
            text: text.to_owned(),
            runs: antheia_md::thin_vec![Run {
                end: text.len(),
                style: Style::default(),
            }],
            ..Inline::default()
        };
        if text.is_empty() {
            let piece = self.isolated(|_, _| Laid {
                height: 0.0,
                first_baseline: None,
            });
            return Label {
                piece,
                w: 0.0,
                h: 0.0,
            };
        }
        let (word, line) = self.measure(&inline, para);
        let w = line.min(max).max(word.min(max)).ceil();
        let piece = self.isolated(|cx, out| cx.flow_at(&inline, 0.0, 0.0, w, para, out));
        let h = piece.height;
        Label { piece, w, h }
    }

}

mod draw;
mod shapes;
use shapes::*;
