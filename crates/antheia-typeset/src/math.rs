//! 公式的排版：把 [`math::parse`] 解析出的树排成一块（宽、基线上方的高、下方的深和要画的
//! 项）。
//!
//! 按 TeX 的排版规则简化：符号按类别（普通、运算、关系……）在中间留不同宽的空，上下标、
//! 分式按「数学轴」（减号的高度）定位置，括号、根号按内容的墨迹高度变高。字用数学字体
//! （`FontKind::Math`，由系统提供），单个字母换成 Unicode 数学斜体字母。
//!
//! 坐标和尺寸都是逻辑像素。

use antheia_md::math::{self, Accent, Class, Font, Grid, Node};
use crate::geom::{Color, Faux, FontKind, Rect, Stroke};

use super::{Cx, Item};

mod support;

pub(crate) use support::polyline;
use support::{drawn_delimiter, italic_letter, letter, named_color, single_glyph, spacing};

/// 括号用放大的字绘制时的最大放大倍数（无量纲，相对于字的自然高度）；更高的括号画出来。
const GLYPH_STRETCH: f32 = 2.2;

/// 排好的一块公式：项的坐标以左端、基线为原点（y 向下）。
#[derive(Default)]
pub(crate) struct MathBox {
    /// 宽度（逻辑像素）。
    pub(crate) w: f32,
    /// 基线上方多高。
    pub(crate) asc: f32,
    /// 基线下方多深。
    pub(crate) desc: f32,
    /// 要画的项，坐标以左端、基线为原点。
    pub(crate) items: Vec<Item>,
}

/// 公式字号的放大系数（无量纲）：数学字体的字面比界面字体小，放大后小写字母的高度
/// 与正文接近。
const SCALE: f32 = 1.1;

/// 公式里的大小层级（TeX 的 display、text、script、scriptscript）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Display,
    Text,
    Script,
    Tiny,
}

impl Level {
    fn scale(self) -> f32 {
        match self {
            Level::Display | Level::Text => 1.0,
            Level::Script => 0.7,
            Level::Tiny => 0.5,
        }
    }

    /// 上下标用的层级。
    fn script(self) -> Level {
        match self {
            Level::Display | Level::Text => Level::Script,
            _ => Level::Tiny,
        }
    }

    /// 分子、分母用的层级。
    fn frac(self) -> Level {
        match self {
            Level::Display => Level::Text,
            Level::Text => Level::Script,
            _ => Level::Tiny,
        }
    }
}

/// 排一个节点时继承的条件：大小层级和文字颜色。
#[derive(Clone, Copy)]
struct Env {
    /// 当前的大小层级。
    level: Level,
    /// 当前文字的颜色。
    color: Color,
}

/// 排好的一个节点和它左右两端算作什么类别（定和旁边留多宽）。
struct Laid {
    /// 排好的项与宽高。
    b: MathBox,
    /// 左右两端当作的类别。
    class: Class,
}

impl Laid {
    fn new(b: MathBox, class: Class) -> Laid {
        Laid { b, class }
    }
}

impl MathBox {
    /// 把 `other` 放到 `(x, y)`（它的基线左端），并撑大自己。
    fn put(&mut self, other: MathBox, x: f32, y: f32) {
        self.asc = self.asc.max(other.asc - y);
        self.desc = self.desc.max(other.desc + y);
        self.w = self.w.max(x + other.w);
        self.items
            .extend(other.items.iter().map(|item| item.moved(x, y, 0)));
    }
}

impl Cx<'_, '_> {
    /// 排公式 `tex`：正文字号 `size`，`display` 为真时是单独成行的（大运算符更大，上下限放在
    /// 正上下方）。
    pub(crate) fn math(&mut self, tex: &str, size: f32, display: bool, color: Color) -> MathBox {
        let node = math::parse(tex);
        let level = if display { Level::Display } else { Level::Text };
        let mut m = Math {
            cx: self,
            size: size * SCALE,
        };
        m.node(&node, Env { level, color }).b
    }
}

struct Math<'c, 'a, 'f> {
    cx: &'c mut Cx<'a, 'f>,
    /// 正文层级的字号（逻辑像素）。
    size: f32,
}

impl Math<'_, '_, '_> {
    /// 当前层级的字号（逻辑像素）。
    fn size(&self, level: Level) -> f32 {
        self.size * level.scale()
    }

    /// 数学轴（分数线、减号）在基线上方多高（逻辑像素）。
    ///
    /// 取字号（TeX 的 axis height 约 0.25 em）的 0.25 倍。
    fn axis(&self, level: Level) -> f32 {
        self.size(level) * 0.25
    }

    /// 分数线、根号的粗细（逻辑像素）：字号的 0.045 倍，至少 0.8（再细会发虚）。
    fn rule(&self, level: Level) -> f32 {
        (self.size(level) * 0.045).max(0.8)
    }

    /// 排一个节点。
    fn node(&mut self, node: &Node, env: Env) -> Laid {
        match node {
            Node::Sym(text, class, font) => Laid::new(self.glyphs(text, *font, env), *class),
            Node::Row(nodes) => Laid::new(self.hlist(nodes, env, false), Class::Ord),
            Node::Frac(num, den, bar, force) => self.frac(num, den, *bar, *force, env),
            Node::Sqrt(index, body) => self.sqrt(index.as_deref(), body, env),
            Node::Scripts(base, sup, sub) => {
                self.scripts(base, sup.as_deref(), sub.as_deref(), env)
            }
            Node::Op(text, big, _) => self.op(text, *big, env),
            Node::Fenced(left, body, right) => {
                let body = self.node(body, env).b;
                let target = self.fence_height(&body, env.level);
                let left = self.delimiter(left, target, env);
                let right = self.delimiter(right, target, env);
                let mut out = MathBox::default();
                let (lw, bw) = (left.w, body.w);
                out.put(left, 0.0, 0.0);
                out.put(body, lw, 0.0);
                out.put(right, lw + bw, 0.0);
                Laid::new(out, Class::Ord)
            }
            Node::Big(delim, level, class) => {
                let target = self.size(env.level) * [1.2, 1.8, 2.4, 3.0][*level as usize - 1];
                Laid::new(self.delimiter(delim, target, env), *class)
            }
            Node::Accent(accent, body) => self.accent(*accent, body, env),
            Node::Stack(base, over, under) => {
                let base = self.node(base, env).b;
                let s = self.size(env.level);
                Laid::new(
                    self.limits(base, over.as_deref(), under.as_deref(), s * 0.1, env),
                    Class::Ord,
                )
            }
            Node::Space(n) => {
                // `\!` 记成 0：往回退一点。
                let mu = if *n == 0 { -3.0 } else { f32::from(*n) };
                let b = MathBox {
                    w: self.size(env.level) * mu / 18.0,
                    ..MathBox::default()
                };
                Laid::new(b, Class::Ord)
            }
            Node::Grid(grid) => Laid::new(self.grid(grid, env), Class::Ord),
            Node::Style(display, body) => {
                let level = match (display, env.level) {
                    (true, _) => Level::Display,
                    (false, Level::Display) => Level::Text,
                    (false, level) => level,
                };
                self.node(body, Env { level, ..env })
            }
            Node::Color(name, body) => {
                let color = named_color(name).unwrap_or(env.color);
                self.node(body, Env { color, ..env })
            }
            Node::Class(class, body) => Laid::new(self.node(body, env).b, *class),
            Node::Boxed(body) => {
                let b = self.node(body, env).b;
                let s = self.size(env.level);
                let (pad, t) = (s * 0.25, self.rule(env.level));
                let (w, top, bottom) = (b.w + pad * 2.0, -(b.asc + pad), b.desc + pad);
                let mut out = MathBox::default();
                out.put(b, pad, 0.0);
                out.items.push(Item::path(
                    vec![
                        Stroke::Line(0.0, top, w, top),
                        Stroke::Line(w, top, w, bottom),
                        Stroke::Line(w, bottom, 0.0, bottom),
                        Stroke::Line(0.0, bottom, 0.0, top),
                    ],
                    t,
                    env.color,
                ));
                out.asc = -top + t;
                out.desc = bottom + t;
                Laid::new(out, Class::Ord)
            }
            Node::Phantom(body) => {
                let mut b = self.node(body, env).b;
                b.items.clear();
                Laid::new(b, Class::Ord)
            }
            Node::Error(text) => {
                let red = Color::hex(if self.cx.dark { 0xff7b72 } else { 0xcf222e });
                let env = Env { color: red, ..env };
                Laid::new(self.glyphs(text, Font::Text, env), Class::Ord)
            }
        }
    }

    /// 一串字：量宽度和墨迹的高低，成一项文字。
    fn glyphs(&mut self, text: &str, font: Font, env: Env) -> MathBox {
        let size = self.size(env.level);
        let kind = if font == Font::Text {
            FontKind::Prose
        } else {
            FontKind::Math
        };
        let shown: String = text.chars().map(|c| letter(c, font)).collect();
        // 换不成数学粗体字母的（中文）模拟加粗。
        let faux = Faux {
            bold: matches!(font, Font::Bold | Font::BoldItalic) && shown == text,
            italic: false,
        };
        let frame = &mut *self.cx.frame;
        let (mut w, mut asc, mut desc) = (0f32, 0f32, 0f32);
        for c in shown.chars() {
            w += frame.advance_faux(kind, faux, size, c);
            if let Some((top, bottom)) = frame.ink(kind, faux, size, c) {
                asc = asc.max(top);
                desc = desc.max(bottom);
            }
        }
        let item = Item::Text {
            x: 0.0,
            baseline: 0.0,
            text: shown.into(),
            font: kind,
            faux,
            size,
            color: env.color,
            span: None,
        };
        MathBox {
            w,
            asc,
            desc,
            items: vec![item],
        }
    }

    /// 横着排一串，按类别留空（TeX 的规则：关系两边宽、运算两边中、大运算符旁边窄，上下标里
    /// 只留窄的）。
    ///
    /// `lead` 为真时开头当作接在一个普通符号后面（`aligned` 里 `&=` 的 `=` 左边也要留空）。
    fn hlist(&mut self, nodes: &[Node], env: Env, lead: bool) -> MathBox {
        let mut laid: Vec<Laid> = nodes.iter().map(|n| self.node(n, env)).collect();
        // 前面没有东西、跟在运算或括号后面的「+」「−」是正负号，不是二元运算。
        for i in 0..laid.len() {
            if laid[i].class != Class::Bin {
                continue;
            }
            let prev = if i == 0 {
                (!lead).then_some(Class::Bin)
            } else {
                Some(laid[i - 1].class)
            };
            let next = laid.get(i + 1).map(|l| l.class);
            let unary = prev.is_some_and(|p| {
                matches!(
                    p,
                    Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct
                )
            });
            if unary || next.is_none_or(|n| matches!(n, Class::Rel | Class::Close | Class::Punct)) {
                laid[i].class = Class::Ord;
            }
        }
        let script = matches!(env.level, Level::Script | Level::Tiny);
        let mu = self.size(env.level) / 18.0;
        let mut out = MathBox::default();
        let mut x = 0.0;
        let mut prev = lead.then_some(Class::Ord);
        for item in laid {
            if let Some(p) = prev {
                x += spacing(p, item.class, script) * mu;
            }
            prev = Some(item.class);
            let w = item.b.w;
            out.put(item.b, x, 0.0);
            x += w;
        }
        out.w = out.w.max(x);
        out
    }

    /// 排分式 `num / den`；`bar` 为假时排成 `\binom` 的无横线形式（两边加圆括号）。
    fn frac(&mut self, num: &Node, den: &Node, bar: bool, force: Option<bool>, env: Env) -> Laid {
        let level = match (force, env.level) {
            (Some(true), _) => Level::Display,
            (Some(false), Level::Display) => Level::Text,
            (_, level) => level,
        };
        let inner = Env {
            level: level.frac(),
            ..env
        };
        let n = self.node(num, inner).b;
        let d = self.node(den, inner).b;
        let (s, t, axis) = (self.size(level), self.rule(level), self.axis(level));
        let display = level == Level::Display;
        let pad = s * 0.12;
        // 上下留白取自 TeX 的分数参数（单位 em）：display 样式上 0.677、下 0.686，其余样式
        // 上 0.394、下 0.345。
        let w = n.w.max(d.w) + pad * 2.0;
        let (mut u, mut v) = if display {
            (s * 0.677, s * 0.686)
        } else {
            (s * 0.394, s * 0.345)
        };
        if bar {
            let gap = if display { t * 3.0 } else { t };
            u = u.max(axis + t / 2.0 + gap + n.desc);
            v = v.max(d.asc - axis + t / 2.0 + gap);
        } else {
            let clear = if display { t * 7.0 } else { t * 3.0 };
            let gap = (u - n.desc) - (d.asc - v);
            if gap < clear {
                u += (clear - gap) / 2.0;
                v += (clear - gap) / 2.0;
            }
        }
        let mut out = MathBox::default();
        let (nw, dw) = (n.w, d.w);
        out.put(n, (w - nw) / 2.0, -u);
        out.put(d, (w - dw) / 2.0, v);
        out.w = w;
        if bar {
            out.items.push(Item::Fill {
                rect: Rect::new(pad / 2.0, -axis - t / 2.0, w - pad, t),
                color: env.color,
                radius: 0.0,
            });
            out.asc = out.asc.max(axis + t);
        }
        if !bar {
            // `\binom`：两边加圆括号。
            let target = self.fence_height(&out, level);
            let env = Env { level, ..env };
            let left = self.delimiter("(", target, env);
            let right = self.delimiter(")", target, env);
            let mut wrapped = MathBox::default();
            let lw = left.w;
            wrapped.put(left, 0.0, 0.0);
            wrapped.put(out, lw, 0.0);
            let x = wrapped.w;
            wrapped.put(right, x, 0.0);
            return Laid::new(wrapped, Class::Ord);
        }
        Laid::new(out, Class::Ord)
    }

    /// 排根号 `body`；`index` 是开方次数（`\sqrt[3]` 里的 `3`）。
    fn sqrt(&mut self, index: Option<&Node>, body: &Node, env: Env) -> Laid {
        let b = self.node(body, env).b;
        let (s, t) = (self.size(env.level), self.rule(env.level));
        let phi = if env.level == Level::Display {
            s * 0.25
        } else {
            t
        };
        let clearance = t + phi / 4.0;
        let body_top = b.asc.max(s * 0.45);
        let top = -(body_top + clearance) - t / 2.0;
        let bottom = b.desc.max(s * 0.05) + s * 0.05;
        let h = bottom - top;
        let rw = (s * 0.42 + h * 0.12).min(s * 0.9);
        // 开方次数：小两级，放在根号左上，宽了就把根号往右挪。
        let index = index.map(|i| {
            self.node(
                i,
                Env {
                    level: Level::Tiny,
                    ..env
                },
            )
            .b
        });
        let shift = index.as_ref().map_or(0.0, |i| (i.w - rw * 0.55).max(0.0));
        let x = |v: f32| v + shift;
        let p0 = (x(0.0), top + h * 0.62);
        let p1 = (x(rw * 0.22), top + h * 0.54);
        let p2 = (x(rw * 0.5), bottom);
        let p3 = (x(rw), top);
        let end = x(rw) + s * 0.08 + b.w + s * 0.06;
        let mut out = MathBox::default();
        let body_x = x(rw) + s * 0.08;
        out.put(b, body_x, 0.0);
        out.items.push(Item::path(
            vec![
                Stroke::Line(p0.0, p0.1, p1.0, p1.1),
                Stroke::Line(p2.0, p2.1, p3.0, p3.1),
                Stroke::Line(p3.0, p3.1, end, p3.1),
            ],
            t,
            env.color,
        ));
        out.items.push(Item::path(
            vec![Stroke::Line(p1.0, p1.1, p2.0, p2.1)],
            t * 1.9,
            env.color,
        ));
        if let Some(i) = index {
            let y = top + h * 0.5 - i.desc;
            let ix = x(rw * 0.55) - i.w;
            out.put(i, ix, y);
        }
        out.w = out.w.max(end);
        out.asc = out.asc.max(-top + t);
        out.desc = out.desc.max(bottom);
        Laid::new(out, Class::Ord)
    }

}

mod parts;
mod grid;
