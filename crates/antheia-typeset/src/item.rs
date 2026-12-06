// 移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），原文件 crates/winc-typeset/src/lib.rs；按职责拆分。

use super::*;

impl Item {
    /// 上下边缘（块里的坐标）；文字算上选中时铺底色的范围。
    pub fn span_y(&self) -> (f32, f32) {
        match self {
            Item::Text { baseline, size, .. } => (baseline - size * 1.2, baseline + size * 0.5),
            Item::Fill { rect, .. }
            | Item::Corners { rect, .. }
            | Item::Image { rect, .. }
            | Item::Link { rect, .. }
            | Item::Spot { rect, .. }
            | Item::Check { rect, .. }
            | Item::Code { rect, .. }
            | Item::Table { rect, .. }
            | Item::Path { rect, .. }
            | Item::Polygon { rect, .. } => (rect.y, rect.bottom()),
        }
    }

    /// 左右边缘（块内坐标）；文字按各字符的宽度计算，宽度未知时只计算起点。
    pub fn span_x(&self) -> (f32, f32) {
        match self {
            Item::Text { x, span, .. } => {
                let w = span.as_ref().map_or(0.0, |s| s.advances.iter().sum());
                (*x, x + w)
            }
            Item::Fill { rect, .. }
            | Item::Corners { rect, .. }
            | Item::Image { rect, .. }
            | Item::Link { rect, .. }
            | Item::Spot { rect, .. }
            | Item::Check { rect, .. }
            | Item::Code { rect, .. }
            | Item::Table { rect, .. }
            | Item::Path { rect, .. }
            | Item::Polygon { rect, .. } => (rect.x, rect.right()),
        }
    }
}

/// 一段能选中的文字在块文字（[`LaidBlock::text`]）里从哪个字符开始、每个字的宽度，以及在
/// 原文中的位置。
#[derive(Clone)]
pub struct Span {
    /// 这一段在块文字里的起点（字符偏移）。
    pub start: usize,
    /// 每个字的宽度（逻辑像素）。
    pub advances: Arc<[f32]>,
    /// 第一个字在原文中的位置（字节偏移，相对所在顶层块的起点）；由原文生成的文字（提示块的
    /// 标题、图里的字）为 `None`。
    pub source: Option<u32>,
    /// 原文不连续之处：（第几个字，该字相对 `source` 的字节偏移），按字的先后排列。
    ///
    /// 其余的字在原文中紧接前一个字。
    pub jumps: Option<Arc<[(u32, u32)]>>,
}

impl Span {
    /// 第 `k` 个字（`k` 可以等于字数，即末尾）在原文中的位置，`text` 是这一段的文字。
    pub fn source_of(&self, text: &str, k: usize) -> Option<usize> {
        let at = self.source? as usize;
        let (from, base) = self
            .jumps
            .iter()
            .flat_map(|j| j.iter())
            .rev()
            .find(|&&(i, _)| i as usize <= k)
            .map_or((0, 0), |&(i, d)| (i as usize, d as usize));
        let bytes: usize = text
            .chars()
            .skip(from)
            .take(k - from)
            .map(char::len_utf8)
            .sum();
        Some(at + base + bytes)
    }

    /// 原文位置在 `source`（相对顶层块）之前的字有几个：选区的两端换成这一段里的字。
    pub fn chars_before(&self, text: &str, source: usize) -> usize {
        match self.char_at_source(text, source) {
            Some(k) if self.source_of(text, k).is_some_and(|s| s < source) => {
                (k + 1).min(self.advances.len())
            }
            Some(k) => k,
            None => 0,
        }
    }

    /// 原文位置 `source`（相对顶层块）落在第几个字之前：取原文位置不超过它的最后一个字；
    /// 比第一个字还靠前时为 `None`。
    pub fn char_at_source(&self, text: &str, source: usize) -> Option<usize> {
        let at = self.source? as usize;
        if at > source {
            return None;
        }
        let jumps = self.jumps.as_deref().unwrap_or_default();
        let (mut next, mut pos) = (0, at);
        for (k, c) in text.chars().enumerate() {
            while let Some(&(i, d)) = jumps.get(next)
                && i as usize <= k
            {
                pos = at + d as usize;
                next += 1;
            }
            // 第一个字的位置就是 `at`，不超过 `source`，所以这里的 `k` 至少是 1。
            if pos > source {
                return Some(k - 1);
            }
            pos += c.len_utf8();
        }
        let count = self.advances.len();
        Some(if pos <= source {
            count
        } else {
            count.saturating_sub(1)
        })
    }
}

/// 要画的一项。
///
/// 文字、宽度用 `Arc` 存，排版缓存（[`Memo`]）里取出来挪个位置就能用，
/// 不用再分配。坐标都是逻辑像素，相对顶层块的左上角。
#[derive(Clone)]
pub enum Item {
    /// 一段文字。
    Text {
        /// 相对顶层块左上角的横坐标。
        x: f32,
        /// 基线相对顶层块左上角的纵坐标。
        baseline: f32,
        /// 文字内容。
        text: Arc<str>,
        /// 字体。
        font: FontKind,
        /// 模拟的粗体与斜体。
        faux: Faux,
        /// 字号（逻辑像素）。
        size: f32,
        /// 颜色。
        color: Color,
        /// 能选中时在块文字里的位置；列表记号这类不算文字的为 `None`。
        span: Option<Span>,
    },
    /// 圆角半径为 `radius`（逻辑像素）的底色。
    Fill {
        /// 范围。
        rect: Rect,
        /// 颜色。
        color: Color,
        /// 圆角半径。
        radius: f32,
    },
    /// 四个角半径各不相同的底色，`radii` 依次是左上、右上、右下、左下（逻辑像素）。
    Corners {
        /// 范围。
        rect: Rect,
        /// 颜色。
        color: Color,
        /// 四个角的半径。
        radii: [f32; 4],
    },
    /// 一张图片。
    Image {
        /// 范围。
        rect: Rect,
        /// 图片对应的本地文件。
        path: PathBuf,
        /// 图片在块文字中的字符序号及其在原文中的位置（相对顶层块）。
        ///
        /// 点击图片时光标移到该位置；图片在块文字中不占字符。
        at: Option<(usize, u32)>,
    },
    /// 链接能点的范围，不画。
    Link {
        /// 范围。
        rect: Rect,
        /// 链接的地址。
        url: Arc<str>,
    },
    /// 点击时光标移到原文 `at` 处的范围，不画：单独成行的公式中没有可定位的文字。
    ///
    /// `at` 同 [`Item::Image`] 的 `at`：块文字中的字符序号和原文中的位置（相对顶层块）。
    Spot {
        /// 范围。
        rect: Rect,
        /// 块文字中的字符序号和原文中的位置。
        at: (usize, u32),
    },
    /// 任务列表的勾选框：`source` 是 `[ ]` 在原文中的位置（相对顶层块的开头），点击时切换。
    Check {
        /// 范围。
        rect: Rect,
        /// 是否已勾选。
        checked: bool,
        /// `[ ]` 在原文中的位置。
        source: u32,
    },
    /// 代码块的范围和内容：鼠标悬停时右上角显示复制按钮。
    ///
    /// `diagram` 为真时表示 mermaid 图的范围和源码，复制按钮左侧另显示全屏按钮。
    Code {
        /// 范围。
        rect: Rect,
        /// 代码或图的源码。
        text: Arc<str>,
        /// 是否为 mermaid 图。
        diagram: bool,
    },
    /// 表格的范围和单元格。
    ///
    /// `cols`、`rows` 是各列宽度和各行高度（从 `rect` 的左上角起），点击单元格时只在该单元格内
    /// 查找文字。可编辑的预览中光标位于该表格时，`align` 是光标所在列的对齐方式，
    /// 表格上方绘制工具栏。
    Table {
        /// 范围。
        rect: Rect,
        /// 光标所在列的对齐方式。
        align: Option<Align>,
        /// 各列的宽度。
        cols: Arc<[f32]>,
        /// 各行的高度。
        rows: Arc<[f32]>,
    },
    /// 一组线（公式的根号、括号，图的边框、连线），`rect` 是外框。
    Path {
        /// 外框。
        rect: Rect,
        /// 各段线。
        strokes: Arc<[Stroke]>,
        /// 线宽（逻辑像素）。
        width: f32,
        /// 颜色。
        color: Color,
    },
    /// 填色的凸多边形（图里的菱形、箭头）。
    Polygon {
        /// 外框。
        rect: Rect,
        /// 各顶点。
        points: Arc<[(f32, f32)]>,
        /// 颜色。
        color: Color,
    },
}

impl Item {
    /// 返回宽 `width`（逻辑像素）的线 `strokes` 组成的一项；`rect` 取所有线段的包围盒，
    /// 四周加上一半线宽。
    pub fn path(strokes: Vec<Stroke>, width: f32, color: Color) -> Item {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let mut grow = |x: f32, y: f32, r: f32| {
            (x0, y0, x1, y1) = (x0.min(x - r), y0.min(y - r), x1.max(x + r), y1.max(y + r));
        };
        for &stroke in &strokes {
            match stroke {
                Stroke::Line(ax, ay, bx, by) => {
                    grow(ax, ay, 0.0);
                    grow(bx, by, 0.0);
                }
                Stroke::Circle(cx, cy, r) | Stroke::Arc(cx, cy, r, ..) => grow(cx, cy, r),
            }
        }
        let half = width / 2.0;
        Item::Path {
            rect: Rect::new(x0 - half, y0 - half, x1 - x0 + width, y1 - y0 + width),
            strokes: strokes.into(),
            width,
            color,
        }
    }

    /// 返回填色的凸多边形 `points` 组成的一项；`rect` 取各点的包围盒。
    pub fn polygon(points: Vec<(f32, f32)>, color: Color) -> Item {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in &points {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        Item::Polygon {
            rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
            points: points.into(),
            color,
        }
    }

    /// 将该项记下的原文位置（相对顶层块，来自解析结果）按 `drift` 换算为当前文字中的位置。
    ///
    /// 一段文字只记起点，其中各字的位置按起点依次推算：改动位于一段文字中间时，改动之后的字
    /// 有偏差，重新解析后恢复准确。
    pub(crate) fn shift_source(&mut self, drift: Drift) {
        let shift = |at: &mut u32| {
            *at = u32::try_from(drift.moved(*at as usize)).unwrap_or(u32::MAX);
        };
        match self {
            Item::Text {
                span: Some(span), ..
            } => {
                if let Some(src) = &mut span.source {
                    shift(src);
                }
            }
            Item::Image {
                at: Some((_, src)), ..
            }
            | Item::Spot { at: (_, src), .. } => shift(src),
            Item::Check { source, .. } if *source != u32::MAX => shift(source),
            _ => {}
        }
    }
}
