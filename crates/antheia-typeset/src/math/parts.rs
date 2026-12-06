// 移植自 Winc（Apache-2.0），按职责从上级文件拆出。

use super::*;

impl Math<'_, '_, '_> {
    /// 排上下标：`base` 后面接上标 `sup`、下标 `sub`。
    pub(super) fn scripts(&mut self, base: &Node, sup: Option<&Node>, sub: Option<&Node>, env: Env) -> Laid {
        // 大运算符、`\overbrace` 这类的上下标放在正上下方。
        let stacked = match base {
            Node::Op(_, _, limits) => limits.unwrap_or(env.level == Level::Display),
            Node::Accent(Accent::OverBrace | Accent::UnderBrace, _) => true,
            _ => false,
        };
        let laid = self.node(base, env);
        let s = self.size(env.level);
        if stacked {
            let gap = s * 0.15;
            return Laid::new(self.limits(laid.b, sup, sub, gap, env), laid.class);
        }
        let b = laid.b;
        let script = Env {
            level: env.level.script(),
            ..env
        };
        let ss = self.size(script.level);
        let t = self.rule(env.level);
        let up = sup.map(|n| self.node(n, script).b);
        let down = sub.map(|n| self.node(n, script).b);
        let mut u = 0.0;
        let mut v = 0.0;
        // 上标至少抬起、下标至少下沉的比例（相对字号）取自 TeX 的上下标参数。
        if let Some(up) = &up {
            let min = if env.level == Level::Display {
                0.413
            } else {
                0.363
            };
            u = (b.asc - ss * 0.38).max(s * min).max(up.desc + s * 0.11);
        }
        if let Some(down) = &down {
            v = (b.desc + ss * 0.05).max(s * 0.15).max(down.asc - s * 0.36);
        }
        if let (Some(up), Some(down)) = (&up, &down) {
            v = v.max(s * 0.247);
            let gap = (u - up.desc) - (down.asc - v);
            if gap < t * 4.0 {
                v += t * 4.0 - gap;
                let psi = s * 0.36 - (u - up.desc);
                if psi > 0.0 {
                    u += psi;
                    v -= psi;
                }
            }
        }
        // 斜体字母右上角往外伸，上标往右挪一点。
        let kern = if italic_letter(base) { s * 0.05 } else { 0.0 };
        let bw = b.w;
        let mut out = MathBox::default();
        out.put(b, 0.0, 0.0);
        let mut right: f32 = bw;
        if let Some(up) = up {
            right = right.max(bw + kern + up.w);
            out.put(up, bw + kern, -u);
        }
        if let Some(down) = down {
            right = right.max(bw + down.w);
            out.put(down, bw, v);
        }
        out.w = right + s * 0.05;
        Laid::new(out, laid.class)
    }

    /// 上下限放在 `base` 的正上方、正下方（`\sum_{i=1}^n`、`\overset`）。
    pub(super) fn limits(
        &mut self,
        base: MathBox,
        over: Option<&Node>,
        under: Option<&Node>,
        gap: f32,
        env: Env,
    ) -> MathBox {
        let script = Env {
            level: env.level.script(),
            ..env
        };
        let s = self.size(env.level);
        let over = over.map(|n| self.node(n, script).b);
        let under = under.map(|n| self.node(n, script).b);
        let w = base
            .w
            .max(over.as_ref().map_or(0.0, |b| b.w))
            .max(under.as_ref().map_or(0.0, |b| b.w));
        let (base_asc, base_desc, bw) = (base.asc, base.desc, base.w);
        let mut out = MathBox::default();
        out.put(base, (w - bw) / 2.0, 0.0);
        if let Some(o) = over {
            let y = -(base_asc + gap.max(s * 0.2 - o.desc) + o.desc);
            let ow = o.w;
            out.put(o, (w - ow) / 2.0, y);
            out.asc += s * 0.05;
        }
        if let Some(u) = under {
            let y = base_desc + gap.max(s * 0.6 - u.asc).min(s * 0.4) + u.asc;
            let uw = u.w;
            out.put(u, (w - uw) / 2.0, y);
            out.desc += s * 0.05;
        }
        out.w = w;
        out
    }

    /// 排运算符 `text`；`big` 为真时按层级放大（`\sum`、`\int` 这类大运算符）。
    pub(super) fn op(&mut self, text: &str, big: bool, env: Env) -> Laid {
        if !big {
            return Laid::new(self.glyphs(text, Font::Roman, env), Class::Op);
        }
        let integral = matches!(text, "∫" | "∬" | "∭" | "∮" | "∯");
        let factor = match (env.level == Level::Display, integral) {
            (true, true) => 2.0,
            (true, false) => 1.45,
            (false, true) => 1.2,
            (false, false) => 1.05,
        };
        let s = self.size(env.level);
        let mut b = self.glyphs(text, Font::Roman, env);
        // 换成大字号，墨迹的中间对着数学轴。
        if let Some(Item::Text { size, .. }) = b.items.first_mut() {
            *size = s * factor;
        }
        let w = self.cx.frame.measure(FontKind::Math, s * factor, text);
        let (mut asc, mut desc) = (0f32, 0f32);
        for c in text.chars() {
            if let Some((top, bottom)) =
                self.cx
                    .frame
                    .ink(FontKind::Math, Faux::default(), s * factor, c)
            {
                asc = asc.max(top);
                desc = desc.max(bottom);
            }
        }
        let dy = (asc - desc) / 2.0 - self.axis(env.level);
        let mut out = MathBox::default();
        out.put(
            MathBox {
                w,
                asc,
                desc,
                items: std::mem::take(&mut b.items),
            },
            0.0,
            dy,
        );
        out.w = w + if integral { s * 0.1 } else { 0.0 };
        Laid::new(out, Class::Op)
    }

    /// 在 `body` 上方或下方画重音 `accent`（横线、帽、波浪号、箭头、点、花括号等）。
    pub(super) fn accent(&mut self, accent: Accent, body: &Node, env: Env) -> Laid {
        let b = self.node(body, env).b;
        let (s, t) = (self.size(env.level), self.rule(env.level));
        let single = single_glyph(body);
        let skew = if italic_letter(body) { s * 0.06 } else { 0.0 };
        let cx = b.w / 2.0 + skew;
        let (asc, desc, bw) = (b.asc.max(s * 0.45), b.desc, b.w);
        let mut out = MathBox::default();
        out.put(b, 0.0, 0.0);
        let color = env.color;
        let top = -(asc + s * 0.1);
        let narrow = |w: f32| if single { s * 0.45 } else { w.max(s * 0.45) };
        match accent {
            Accent::Bar => {
                let w = if single { s * 0.45 } else { bw };
                let x = if single { cx - w / 2.0 } else { 0.0 };
                out.items.push(Item::Fill {
                    rect: Rect::new(x, top - t, w, t),
                    color,
                    radius: 0.0,
                });
                out.asc = out.asc.max(-top + t);
            }
            Accent::Underline => {
                let y = desc + s * 0.1;
                out.items.push(Item::Fill {
                    rect: Rect::new(0.0, y, bw, t),
                    color,
                    radius: 0.0,
                });
                out.desc = out.desc.max(y + t);
            }
            Accent::Hat | Accent::Check => {
                let w = narrow(bw.min(s * 3.0));
                let h = s * 0.13 + w * 0.04;
                let (base, peak) = if accent == Accent::Hat {
                    (top, top - h)
                } else {
                    (top - h, top)
                };
                out.items.push(Item::path(
                    vec![
                        Stroke::Line(cx - w / 2.0, base, cx, peak),
                        Stroke::Line(cx, peak, cx + w / 2.0, base),
                    ],
                    t,
                    color,
                ));
                out.asc = out.asc.max(-top + h + t);
            }
            Accent::Tilde => {
                let w = narrow(bw.min(s * 3.0));
                let h = s * 0.07;
                let points: Vec<(f32, f32)> = (0..=12)
                    .map(|k| {
                        let f = k as f32 / 12.0;
                        let y = top - h - (f * std::f32::consts::TAU).sin() * h;
                        (cx - w / 2.0 + f * w, y)
                    })
                    .collect();
                out.items
                    .push(Item::path(polyline(&points), t * 1.1, color));
                out.asc = out.asc.max(-top + h * 2.0 + t);
            }
            Accent::Vec | Accent::LeftArrow => {
                let w = if single { s * 0.5 } else { bw };
                let (x0, x1) = if single {
                    (cx - w / 2.0, cx + w / 2.0)
                } else {
                    (0.0, bw)
                };
                let y = top - s * 0.08;
                let head = s * 0.13;
                let (tip, dir) = if accent == Accent::Vec {
                    (x1, -1.0)
                } else {
                    (x0, 1.0)
                };
                out.items.push(Item::path(
                    vec![
                        Stroke::Line(x0, y, x1, y),
                        Stroke::Line(tip, y, tip + dir * head, y - head * 0.7),
                        Stroke::Line(tip, y, tip + dir * head, y + head * 0.7),
                    ],
                    t,
                    color,
                ));
                out.asc = out.asc.max(-y + head);
            }
            Accent::Dot | Accent::DDot => {
                let r = s * 0.055;
                let y = top - r * 2.0;
                let xs: &[f32] = if accent == Accent::Dot {
                    &[0.0]
                } else {
                    &[-s * 0.12, s * 0.12]
                };
                for dx in xs {
                    out.items.push(Item::Fill {
                        rect: Rect::new(cx + dx - r, y - r, r * 2.0, r * 2.0),
                        color,
                        radius: r,
                    });
                }
                out.asc = out.asc.max(-y + r);
            }
            Accent::OverBrace | Accent::UnderBrace => {
                let h = s * 0.25;
                let (y0, dir) = if accent == Accent::OverBrace {
                    (top, -1.0)
                } else {
                    (desc + s * 0.1, 1.0)
                };
                let mid = bw / 2.0;
                let points = [
                    (0.0, y0),
                    (h * 0.5, y0 + dir * h * 0.5),
                    (mid - h * 0.5, y0 + dir * h * 0.5),
                    (mid, y0 + dir * h),
                    (mid + h * 0.5, y0 + dir * h * 0.5),
                    (bw - h * 0.5, y0 + dir * h * 0.5),
                    (bw, y0),
                ];
                out.items.push(Item::path(polyline(&points), t, color));
                if dir < 0.0 {
                    out.asc = out.asc.max(-(y0 - h) + t);
                } else {
                    out.desc = out.desc.max(y0 + h + t);
                }
            }
        }
        Laid::new(out, Class::Ord)
    }

}
