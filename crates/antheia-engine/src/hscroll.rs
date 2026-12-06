//! 宽表格的横向滚动。偏移直接作用在排好的项上，光标、选区、点击不用另算。

use std::sync::Arc;

use crate::Engine;

impl Engine {
    /// 内容坐标 `(x, y)` 下若有可横向滚动的表格，按 `dx` 滚动并返回 `true`。
    pub fn scroll_table(&mut self, x: f32, y: f32, dx: f32) -> bool {
        let Some(laid) = self.laid.as_mut() else { return false };
        let i = laid.block_at(y);
        let Some((_, block)) = laid.blocks.get_mut(i) else { return false };
        let top = laid.tops[i];
        let Some(k) = block.scrolls.iter().position(|s| s.rect.contains(x, y - top)) else { return false };
        let target = block.scrolls[k].offset + dx;
        let moved = Arc::make_mut(block).scroll_to(k, target);
        let offsets = block.scrolls.iter().map(|s| s.offset).collect();
        self.hscroll.insert(i, offsets);
        moved
    }

    /// 让光标所在的格子露出来：光标落在滚动区可见范围之外时滚过去。
    pub fn reveal_caret_in_table(&mut self) {
        let head = self.buffer().selection().head;
        let Some(laid) = self.laid.as_ref() else { return };
        let Some((cx, cy, _)) = laid.point_of(head) else { return };
        let i = laid.block_at(cy);
        let top = laid.tops[i];
        let Some((k, s)) = laid.blocks[i].1.scrolls.iter().enumerate().find(|(_, s)| s.rect.contains(s.rect.x + 1.0, cy - top)) else { return };
        let margin = 24.0;
        let dx = if cx < s.rect.x + margin {
            cx - s.rect.x - margin
        } else if cx > s.rect.right() - margin {
            cx - s.rect.right() + margin
        } else {
            return;
        };
        let target = s.offset + dx;
        let laid = self.laid.as_mut().expect("上面取过");
        let block = &mut laid.blocks[i].1;
        Arc::make_mut(block).scroll_to(k, target);
        let offsets = block.scrolls.iter().map(|s| s.offset).collect();
        self.hscroll.insert(i, offsets);
    }

    /// 重新排版后按记下的偏移恢复各表格的滚动位置。
    pub(crate) fn restore_hscroll(&mut self) {
        let Some(laid) = self.laid.as_mut() else { return };
        self.hscroll.retain(|&i, offsets| {
            let Some((_, block)) = laid.blocks.get_mut(i) else { return false };
            if block.scrolls.is_empty() {
                return false;
            }
            for (k, &off) in offsets.iter().enumerate() {
                if block.scrolls.get(k).is_some_and(|s| s.offset != off) {
                    Arc::make_mut(block).scroll_to(k, off);
                }
            }
            true
        });
    }
}

/// 宽表格底下滚动条的可点范围高度（逻辑像素）。
pub const TABLE_BAR_HIT: f32 = 12.0;

/// 一个宽表格的横向滚动状态，坐标为内容坐标。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableBar {
    /// 所在块。
    pub block: usize,
    /// 块里第几个宽表格。
    pub index: usize,
    /// 滚动区左缘与宽度。
    pub x: f32,
    pub w: f32,
    /// 滚动区底边。
    pub bottom: f32,
    pub offset: f32,
    pub max: f32,
    pub content: f32,
}

impl TableBar {
    /// 滑块的左缘与长度。
    pub fn thumb(&self) -> (f32, f32) {
        let len = (self.w * self.w / self.content.max(1.0)).max(28.0).min(self.w);
        (self.x + (self.w - len) * (self.offset / self.max.max(1.0)).clamp(0.0, 1.0), len)
    }

    /// 指针横移 `dx` 对应的滚动距离。
    pub fn ratio(&self) -> f32 {
        let (_, len) = self.thumb();
        self.max / (self.w - len).max(1.0)
    }
}

impl Engine {
    /// 内容坐标 `(x, y)` 是否落在某个宽表格的滚动条上。
    pub fn table_bar_at(&self, x: f32, y: f32) -> Option<TableBar> {
        let laid = self.laid.as_ref()?;
        let i = laid.block_at(y);
        let top = *laid.tops.get(i)?;
        let block = &laid.blocks.get(i)?.1;
        block.scrolls.iter().enumerate().find_map(|(k, s)| {
            let bottom = top + s.rect.bottom();
            let hit = s.max() > 0.0 && x >= s.rect.x && x <= s.rect.right() && y <= bottom && y >= bottom - TABLE_BAR_HIT;
            hit.then(|| TableBar { block: i, index: k, x: s.rect.x, w: s.rect.w, bottom, offset: s.offset, max: s.max(), content: s.content })
        })
    }

    /// 把第 `block` 块的第 `index` 个宽表格滚到 `offset`。
    pub fn set_table_offset(&mut self, block: usize, index: usize, offset: f32) -> bool {
        let Some(laid) = self.laid.as_mut() else { return false };
        let Some((_, b)) = laid.blocks.get_mut(block) else { return false };
        if index >= b.scrolls.len() {
            return false;
        }
        let moved = Arc::make_mut(b).scroll_to(index, offset);
        let offsets = b.scrolls.iter().map(|s| s.offset).collect();
        self.hscroll.insert(block, offsets);
        moved
    }
}
