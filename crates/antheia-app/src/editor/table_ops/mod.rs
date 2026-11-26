//! 表格的几何与光标：哪一格、格内哪个字节、怎么在格间移动。
//!
//! ## 为什么单独一个文件
//!
//! 表格光标和正文光标**不是同一套几何**。正文里「点哪个字」是一个
//! 一维问题（`offset_for_point` 在行内定位）；表格里是二维的：
//! 先要找到「哪一行」，再在那一行的**单元格**里定位，而单元格的宽度
//! 取决于整列的排版结果（`table_cols` 缓存）。
//!
//! 这套二维逻辑自成体系，和正文的按键处理几乎不共享代码。放在主文件里
//! 会让 `handle_key` 的分支读起来更远 —— 这里单独收拢，主文件只留
//! 「按 Tab 走下一格」这个意图。

use super::*;
use antheia_doc::TableEdit;

mod cells;
mod insert_hint;

pub(crate) use insert_hint::*;

impl Editor {
    /// 查找鼠标附近的表格列边界。命中测试使用上一帧已经绘制的单元格几何，
    /// 所以拖动起点与实际看到的竖线完全一致，不再重复推导表格坐标。
    pub(crate) fn table_resize_hit(&self, pos: Point<Pixels>) -> Option<(crate::doc_view::TableCacheKey, usize, f32)> {
        let y = f32::from(pos.y);
        let mut best: Option<(f32, crate::doc_view::TableCacheKey, usize, f32)> = None;
        for row in &self.rows {
            if !row.is_table() || !row.box_.contains_y(y) {
                continue;
            }
            let x = f32::from(pos.x);
            let Some(key) = row.table_key else { continue };
            for cell in &row.cells {
                // 最后一列没有右侧可拖边界，避免把表格外的点击误判为调整。
                if cell.col + 1 >= row.cells.len() {
                    continue;
                }
                let distance = (x - (cell.x + cell.width)).abs();
                if distance > 6.0 {
                    continue;
                }
                if best.as_ref().is_none_or(|b| distance < b.0) {
                    best = Some((distance, key, cell.col, cell.width));
                }
            }
        }
        best.map(|(_, key, col, width)| (key, col, width))
    }

    /// 悬停点命中的溢出表格 + 应用 `dx` 后的新滚动量。
    /// 无表格 / 不溢出 / 光标不在表格水平范围附近 → None（放行给页面滚动）。
    pub(crate) fn table_scroll_target(
        &self,
        pos: Point<Pixels>,
        dx: f32,
    ) -> Option<(antheia_layout::BlockId, f32)> {
        let y = f32::from(pos.y);
        let row = self
            .rows
            .iter()
            .rev()
            .find(|r| r.has_cells() && r.box_.contains_y(y))?;
        let overflow = row.table_overflow();
        if overflow <= 0.0 {
            return None;
        }
        // 光标得在表格的水平范围附近（容差 40px：滚最右一列外面的空白
        // 也算在表上，与 `cell_at` 的「钳到最近一格」语义一致）。
        let scroll = row.table_scroll();
        let left = row.box_.text_left - scroll;
        let right = left + row.cells.iter().map(|c| c.width).sum::<f32>();
        let x = f32::from(pos.x);
        if !(x >= left - 40.0 && x <= right + 40.0) {
            return None;
        }
        Some((row.table_key?.id, (scroll + dx).clamp(0.0, overflow)))
    }

    /// 淘汰已不存在的表格列宽缓存。
    ///
    /// `TableCacheKey` 里带 `BlockId`（内容寻址），所以内容没变的表格
    /// 编辑之后 key 还是同一个 —— 用户拖好的列宽必须留住。会失效的只有
    /// 「那个块本身没了或被改写」的条目，按 id 集合过滤掉即可。
    ///
    pub(super) fn prune_table_cols(&mut self) {
        // 与 `TableCacheKey.id` 同一口径：**content_id**（见 doc_view）。
        let alive: std::collections::HashSet<antheia_layout::BlockId> =
            self.doc.layout().units.iter().map(|u| u.content_id).collect();
        self.table_cols.retain(|k, _| alive.contains(&k.id));
        self.table_widths_loaded.retain(|id, _| alive.contains(id));
        // 滚动量跟着表走：表格被改写产生新 id，旧滚动量就是垃圾
        self.table_scroll_x.retain(|id, _| alive.contains(id));
    }

    /// 换文档（打开 / 切标签 / 恢复草稿）时重置列宽状态，并把磁盘上
    /// 为这份文档存过的列宽装进来（BACKLOG F-05）。
    ///
    /// 调用点在 `install_document` 与 `load_tab_state` 里 —— 两处早先
    /// 都是 `table_cols.clear()`，那只清了会话内缓存，没装载存档。
    /// `path` 为 `None`（未命名草稿）没有可归档的键，装出来自然是空。
    pub(super) fn reset_table_widths(&mut self) {
        self.table_cols.clear();
        self.table_freeze = None;
        self.table_widths_loaded.clear();
        // 滚动量是会话内的浏览位置，换文档没有延续的意义
        self.table_scroll_x.clear();
        let Some(p) = self.path.as_ref() else {
            return;
        };
        for entry in crate::session::load_table_widths(&p.to_string_lossy()) {
            self.table_widths_loaded
                .insert(antheia_layout::BlockId(entry.id[0], entry.id[1]), entry.widths);
        }
    }

    /// 开始调整表格列宽。返回 `true` 表示本次鼠标按下已被列宽手势消费。
    pub fn begin_table_resize(&mut self, pos: Point<Pixels>) -> bool {
        let Some((key, col, width)) = self.table_resize_hit(pos) else {
            return false;
        };
        self.table_resize = Some(TableResize {
            key,
            col,
            start_x: f32::from(pos.x),
            start_width: width,
        });
        self.dragging = false;
        true
    }

    /// 按拖动距离更新列宽，并立即写回整张表共享的缓存。
    pub fn update_table_resize(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(resize) = &self.table_resize else { return };
        let width = (resize.start_width + f32::from(pos.x) - resize.start_x)
            .max(crate::doc_view::CELL_MIN_W);
        let cols = self.table_cols.entry(resize.key).or_default();
        if cols.len() <= resize.col {
            cols.resize(resize.col + 1, crate::doc_view::CELL_MIN_W);
        }
        if (cols[resize.col] - width).abs() > 0.25 {
            cols[resize.col] = width;
            cx.notify();
        }
    }

    pub fn end_table_resize(&mut self) {
        // 松手才落盘：鼠标没按在列边界上时这里每个 click 都会被调一次，
        // 不能每次点击都写文件。
        if self.table_resize.take().is_none() {
            return;
        }
        self.refresh_persisted_table_widths();
    }

    /// 把当前列宽并入「已存档」集合并按文档路径落盘（BACKLOG F-05）。
    ///
    /// 会话内的权威宽度先搬进 `table_widths_loaded` —— 之后就算换了
    /// 主题 / 字号让 `table_cols` 全体 miss，也从这里拿，而不是退回
    /// 自然列宽。未命名草稿没有路径键，只并入不落盘。
    pub(crate) fn refresh_persisted_table_widths(&mut self) {
        for (k, v) in &self.table_cols {
            self.table_widths_loaded.insert(k.id, v.clone());
        }
        let Some(p) = self.path.as_ref() else {
            return;
        };
        let entries: Vec<crate::session::TableWidthEntry> = self
            .table_widths_loaded
            .iter()
            .map(|(id, widths)| crate::session::TableWidthEntry {
                id: [id.0, id.1],
                widths: widths.clone(),
            })
            .collect();
        crate::session::save_table_widths(&p.to_string_lossy(), entries);
    }
}
