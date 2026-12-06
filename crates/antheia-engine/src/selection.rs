//! 选区的底色矩形：按显示行合并成整块，跨行时除末行外延伸到版心右缘（Typora 式的选区框）；
//! 没有文字的块（图片、分隔线、图表、公式）整块落在选区内时整块染色。
//!
//! 选区按原文计算：被隐藏的标记（`**`、`[]()`、链接地址）也在选区里，复制时一并带上。

use crate::layout::{Laid, line_box};

/// 一个矩形：x、y、宽、高（内容坐标）。
pub type Rect = (f32, f32, f32, f32);

impl Laid {
    /// 原文 `from..to` 的选区底色。
    pub fn selection_rects(&self, from: usize, to: usize) -> Vec<Rect> {
        if from >= to {
            return Vec::new();
        }
        let first = self.block_of(from).unwrap_or(0);
        let last = self.block_of(to).map_or(self.blocks.len(), |b| b + 1);
        // (块, 行框 y, 行高) → [x0, x1]
        let mut lines: Vec<(usize, f32, f32, f32, f32)> = Vec::new();
        for s in self.spans(first..last) {
            let r0 = self.ranges[s.block].start;
            let start = r0 + s.span.source.unwrap_or(0) as usize;
            if to <= start {
                continue;
            }
            let k0 = if from <= start { 0 } else { s.span.char_at_source(s.text, from - r0).unwrap_or(0) };
            let k1 = s.span.char_at_source(s.text, to - r0).unwrap_or(s.span.advances.len());
            if k1 <= k0 {
                continue;
            }
            let x0 = s.x + s.span.advances[..k0].iter().sum::<f32>();
            let x1 = s.x + s.span.advances[..k1].iter().sum::<f32>();
            let (y, h) = line_box(s.top + s.baseline, s.size);
            match lines.iter_mut().find(|l| l.0 == s.block && (l.1 - y).abs() < h * 0.5) {
                Some(l) => {
                    l.3 = l.3.min(x0);
                    l.4 = l.4.max(x1);
                    l.1 = l.1.min(y);
                    l.2 = l.2.max(h);
                }
                None => lines.push((s.block, y, h, x0, x1)),
            }
        }
        lines.sort_by(|a, b| a.1.total_cmp(&b.1));
        let right = self.key.width;
        let n = lines.len();
        let mut rects: Vec<Rect> = lines
            .iter()
            .enumerate()
            .map(|(i, &(_, y, h, x0, x1))| {
                // 不是最后一行：行尾多出一小段，表示换行符也在选区里（与 Typora 一致，不铺满整行）。
                let x1 = if i + 1 < n { x1 + 6.0 } else { x1 };
                let _ = right;
                (x0, y, (x1 - x0).max(4.0), h)
            })
            .collect();
        // 整块被选中、却没有文字的块。
        for i in first..last.min(self.blocks.len()) {
            let r = &self.ranges[i];
            let b = &self.blocks[i].1;
            if from <= r.start && r.end <= to && !lines.iter().any(|l| l.0 == i) && b.height > 0.0 {
                rects.push((0.0, self.tops[i], right, b.height));
            }
        }
        rects
    }

    /// 所有显示行（按位置从上到下）：行框上缘、下缘、所在块。光标上下移动按它逐行走。
    pub fn lines(&self) -> Vec<(f32, f32, usize)> {
        let mut out: Vec<(f32, f32, usize)> = Vec::new();
        for s in self.spans(0..self.blocks.len()) {
            let (y, h) = line_box(s.top + s.baseline, s.size);
            match out.iter_mut().rev().take(8).find(|l| l.2 == s.block && (l.0 - y).abs() < h * 0.5) {
                Some(l) => {
                    l.0 = l.0.min(y);
                    l.1 = l.1.max(y + h);
                }
                None => out.push((y, y + h, s.block)),
            }
        }
        if let Some(p) = self.phantom {
            out.push((p.y, p.y + p.h, self.block_of(p.at).unwrap_or(0)));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }
}
