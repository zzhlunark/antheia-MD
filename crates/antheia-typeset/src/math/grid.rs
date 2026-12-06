// 移植自 Winc（Apache-2.0），按职责从上级文件拆出。

use super::*;

impl Math<'_, '_, '_> {
    /// 返回包住 `body` 的括号应有多高（逻辑像素）。
    ///
    /// 以数学轴为中心，允许比内容略矮（0.901 取自 TeX 的 delimiter factor）；矮的部分不超过
    /// 半个字号。
    /// 返回包住 `body` 的括号应有多高（逻辑像素）。
    ///
    /// 以数学轴为中心，允许比内容略矮（0.901 取自 TeX 的 delimiter factor）；矮的部分不超过
    /// 半个字号。
    pub(super) fn fence_height(&self, body: &MathBox, level: Level) -> f32 {
        let axis = self.axis(level);
        let delta = (body.asc - axis).max(body.desc + axis);
        (delta * 2.0 * 0.901).max(delta * 2.0 - self.size(level) * 0.5)
    }

    /// 高 `target` 的括号 `delim`：不高时用字，高一点的把字放大，再高的画出来。
    ///
    /// 字最多放大到 [`GLYPH_STRETCH`] 倍。没有画法的符号（`\left a`）不再继续放大：按内容高度
    /// 放大时字号没有上限，数千行的矩阵会要求光栅化数万像素高的字形，占用数 GB 内存。
    pub(super) fn delimiter(&mut self, delim: &str, target: f32, env: Env) -> MathBox {
        let s = self.size(env.level);
        if delim.is_empty() {
            return MathBox {
                w: s * 0.12,
                ..MathBox::default()
            };
        }
        let glyph = self.glyphs(delim, Font::Roman, env);
        let natural = glyph.asc + glyph.desc;
        if target <= natural * 1.1 || natural <= 0.0 {
            return glyph;
        }
        let axis = self.axis(env.level);
        let (top, bottom) = (-axis - target / 2.0, -axis + target / 2.0);
        let t = self.rule(env.level);
        let drawn = drawn_delimiter(delim, top, bottom, s, t);
        let Some((w, strokes, width)) = drawn.filter(|_| target > natural * GLYPH_STRETCH) else {
            // 放大字号，墨迹的中间对着数学轴。
            let f = (target / natural).min(GLYPH_STRETCH);
            let mut big = self.glyphs(
                delim,
                Font::Roman,
                Env {
                    level: env.level,
                    ..env
                },
            );
            let size = s * f;
            if let Some(Item::Text { size: sz, .. }) = big.items.first_mut() {
                *sz = size;
            }
            let w = self.cx.frame.measure(FontKind::Math, size, delim);
            let (asc, desc) = (glyph.asc * f, glyph.desc * f);
            let dy = (asc - desc) / 2.0 - axis;
            let mut out = MathBox::default();
            out.put(
                MathBox {
                    w,
                    asc,
                    desc,
                    items: big.items,
                },
                0.0,
                dy,
            );
            return out;
        };
        MathBox {
            w,
            asc: -top,
            desc: bottom,
            items: vec![Item::path(strokes, width, env.color)],
        }
    }

    /// 排 `\begin{matrix}` 这类网格，按 `grid.align` 对齐各列。
    pub(super) fn grid(&mut self, grid: &Grid, env: Env) -> MathBox {
        let level = if grid.display {
            env.level
        } else {
            match env.level {
                Level::Display => Level::Text,
                level => level,
            }
        };
        let cell_env = Env { level, ..env };
        let s = self.size(level);
        let aligned = !grid.gap;
        let cells: Vec<Vec<MathBox>> = grid
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .enumerate()
                    .map(|(j, cell)| {
                        let nodes = match cell {
                            Node::Row(nodes) => nodes.as_slice(),
                            other => std::slice::from_ref(other),
                        };
                        // `aligned` 的第二、四……列接在 `&` 后面，开头的 `=` 左边也留空。
                        self.hlist(nodes, cell_env, aligned && j % 2 == 1)
                    })
                    .collect()
            })
            .collect();
        let cols = cells.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0f32; cols];
        for row in &cells {
            for (j, cell) in row.iter().enumerate() {
                widths[j] = widths[j].max(cell.w);
            }
        }
        let gap = |j: usize| {
            if j == 0 {
                0.0
            } else if !aligned {
                s
            } else if j.is_multiple_of(2) {
                s * 2.0
            } else {
                0.0
            }
        };
        let align = |j: usize| {
            if aligned {
                grid.align[j % grid.align.len().max(1)]
            } else {
                grid.align
                    .get(j)
                    .or(grid.align.last())
                    .copied()
                    .unwrap_or('c')
            }
        };
        let row_gap = if grid.display { s * 0.25 } else { s * 0.15 };
        let heights: Vec<(f32, f32)> = cells
            .iter()
            .map(|row| {
                row.iter().fold((s * 0.72, s * 0.3), |(a, d), c| {
                    (a.max(c.asc), d.max(c.desc))
                })
            })
            .collect();
        let total: f32 = heights.iter().map(|(a, d)| a + d).sum::<f32>()
            + row_gap * heights.len().saturating_sub(1) as f32;
        let axis = self.axis(level);
        let mut body = MathBox::default();
        let mut y = -axis - total / 2.0;
        for (row, &(a, d)) in cells.into_iter().zip(&heights) {
            let baseline = y + a;
            let mut x = 0.0;
            for (j, cell) in row.into_iter().enumerate() {
                x += gap(j);
                let room = widths[j] - cell.w;
                let dx = match align(j) {
                    'l' => 0.0,
                    'r' => room,
                    _ => room / 2.0,
                };
                body.put(cell, x + dx, baseline);
                x += widths[j];
            }
            y = baseline + d + row_gap;
        }
        body.w = (0..cols).map(|j| gap(j) + widths[j]).sum();
        body.asc = body.asc.max(axis + total / 2.0);
        body.desc = body.desc.max(total / 2.0 - axis);
        if grid.left.is_empty() && grid.right.is_empty() {
            return body;
        }
        let target = total + s * 0.2;
        let pad = s * 0.15;
        let left = if grid.left.is_empty() {
            MathBox::default()
        } else {
            self.delimiter(&grid.left, target, env)
        };
        let right = if grid.right.is_empty() {
            MathBox::default()
        } else {
            self.delimiter(&grid.right, target, env)
        };
        let mut out = MathBox::default();
        let lw = left.w;
        out.put(left, 0.0, 0.0);
        let bw = body.w;
        out.put(body, lw + pad, 0.0);
        out.put(right, lw + pad * 2.0 + bw, 0.0);
        out
    }
}
