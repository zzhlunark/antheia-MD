//! 几何查询：原文位置 ↔ 内容坐标。光标、选区、点击、输入法候选窗都从这里取，与绘制同源。
//!
//! 移植自 Winc `laid.rs` 的 `spans`、`point_of`、`hit`。

use std::ops::Range;

use antheia_typeset::{Item, Span};

use crate::layout::{Laid, line_box};

/// 光标位置：左边缘 x、行框上缘 y、行高（内容坐标）。
pub type Point = (f32, f32, f32);

/// 点击命中的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// 顶层块序号。
    pub block: usize,
    /// 原文位置（字节，相对文档）；点在由原文生成的文字上时为 `None`。
    pub source: Option<usize>,
}

/// 一段可定位的文字及其所在块。
pub(crate) struct SpanRef<'a> {
    pub top: f32,
    pub x: f32,
    pub baseline: f32,
    pub size: f32,
    pub span: &'a Span,
    pub block: usize,
    pub text: &'a str,
}

impl Laid {
    /// `blocks` 范围内的各段文字。
    pub(crate) fn spans(&self, blocks: Range<usize>) -> impl Iterator<Item = SpanRef<'_>> {
        let blocks = blocks.start.min(self.blocks.len())..blocks.end.min(self.blocks.len());
        self.blocks[blocks.clone()].iter().zip(blocks).flat_map(move |((_, b), i)| {
            b.items.iter().filter_map(move |item| match item {
                Item::Text { x, baseline, size, text, span: Some(span), .. } => Some(SpanRef {
                    top: self.tops[i],
                    x: *x,
                    baseline: *baseline,
                    size: *size,
                    span,
                    block: i,
                    text,
                }),
                _ => None,
            })
        })
    }

    /// 包含原文位置 `source` 的顶层块（脚注排在最后、范围不按先后，从后往前找）。
    pub fn block_of(&self, source: usize) -> Option<usize> {
        self.ranges.iter().rposition(|r| r.start <= source && source <= r.end)
    }

    /// 内容 y 处的顶层块。
    pub fn block_at(&self, y: f32) -> usize {
        self.tops.partition_point(|&t| t <= y).saturating_sub(1)
    }

    /// 原文位置 `source` 的光标位置；落在没有文字的块（分隔线、图片）里时为 `None`。
    pub fn point_of(&self, source: usize) -> Option<Point> {
        if let Some(p) = self.phantom.filter(|p| p.at == source) {
            return Some((p.x, p.y, p.h));
        }
        let block = self.block_of(source)?;
        let upstream = self.upstream == Some(source);
        let rel = source - self.ranges[block].start;
        let last_before = |strict: bool| {
            self.spans(block..block + 1)
                .filter(|s| s.span.source.is_some_and(|v| if strict { (v as usize) < rel } else { v as usize <= rel }))
                .max_by_key(|s| s.span.source)
        };
        // 应画在上一显示行末尾：取在它之前结束的那段的末尾。
        if upstream
            && let Some(s) = last_before(true)
            && s.span.char_at_source(s.text, rel) == Some(s.span.advances.len())
        {
            let (y, h) = line_box(s.top + s.baseline, s.size);
            return Some((s.x + s.span.advances.iter().sum::<f32>(), y, h));
        }
        let s = last_before(false)?;
        let k = s.span.char_at_source(s.text, rel)?;
        let (y, h) = line_box(s.top + s.baseline, s.size);
        Some((s.x + s.span.advances[..k].iter().sum::<f32>(), y, h))
    }

    /// 内容坐标 `(x, y)` 处的原文位置：落在字缝取近的一边，不在文字上取最近的行。
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let i = self.block_at(y);
        let blocks = i.saturating_sub(1)..(i + 2).min(self.blocks.len());
        let mut best: Option<((f32, f32), Hit)> = None;
        for s in self.spans(blocks.clone()) {
            let (y0, h) = line_box(s.top + s.baseline, s.size);
            let width: f32 = s.span.advances.iter().sum();
            // 落在行框里为 0；落在行与行之间时按到行中线的距离挑，不让上一块（字号更大的标题）
            // 的行框抢走点击。
            let dy = if y >= y0 && y <= y0 + h { 0.0 } else { (y - (y0 + h / 2.0)).abs() };
            let dx = (s.x - x).max(x - (s.x + width)).max(0.0);
            if best.as_ref().is_some_and(|(d, _)| *d <= (dy, dx)) {
                continue;
            }
            let mut pen = s.x;
            let mut at = s.span.advances.len();
            for (k, w) in s.span.advances.iter().enumerate() {
                if x < pen + w / 2.0 {
                    at = k;
                    break;
                }
                pen += w;
            }
            let source = s.span.source_of(s.text, at).map(|r| r + self.ranges[s.block].start);
            best = Some(((dy, dx), Hit { block: s.block, source }));
        }
        // 图片、公式里没有可定位的字：点中时光标移到它的原文处。
        for block in blocks {
            let top = self.tops[block];
            for item in &self.blocks[block].1.items {
                let spot = match item {
                    Item::Image { rect, at: Some(at), .. } | Item::Spot { rect, at } => Some((rect, at)),
                    _ => None,
                };
                if let Some((rect, (_, source))) = spot
                    && rect.contains(x, y - top)
                {
                    let source = Some(self.ranges[block].start + *source as usize);
                    return Some(Hit { block, source });
                }
            }
        }
        best.map(|(_, hit)| hit)
    }

    /// 内容坐标处的链接地址。
    pub fn link_at(&self, x: f32, y: f32) -> Option<std::sync::Arc<str>> {
        let i = self.block_at(y);
        let top = *self.tops.get(i)?;
        self.blocks[i].1.items.iter().find_map(|item| match item {
            Item::Link { rect, url } if rect.contains(x, y - top) => Some(url.clone()),
            _ => None,
        })
    }

    /// 内容坐标处的任务框：返回 `[ ]` 在原文中的位置（相对文档）。
    pub fn check_at(&self, x: f32, y: f32) -> Option<usize> {
        let i = self.block_at(y);
        let top = *self.tops.get(i)?;
        self.blocks[i].1.items.iter().find_map(|item| match item {
            Item::Check { rect, source, .. } if rect.inset(-3.0, -3.0).contains(x, y - top) => {
                Some(self.ranges[i].start + *source as usize)
            }
            _ => None,
        })
    }

    /// 内容纵坐标 `y0..y1` 覆盖的块的原文范围（视口裁剪用）。
    pub fn source_window(&self, y0: f32, y1: f32) -> std::ops::Range<usize> {
        let (a, b) = (self.block_at(y0), self.block_at(y1));
        let lo = self.ranges.get(a).map_or(0, |r| r.start);
        let hi = self.ranges.get(b).map_or(usize::MAX, |r| r.end);
        lo..hi
    }
}
