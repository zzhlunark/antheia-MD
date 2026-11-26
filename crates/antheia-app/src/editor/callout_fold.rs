//! 提示块折叠：折叠集合同步、点击切换与淡入 / 淡出遮罩进度。

use super::*;

impl Editor {
    /// 根据当前文档布局把折叠提示块转换为隐藏行。布局重建后行号可能变化，
    /// 因此状态只保存顶层块下标，行集合每帧从最新布局派生。
    pub fn sync_collapsed_callouts(&mut self) {
        let mut hidden = Vec::new();
        for &block in &self.collapsed_callouts {
            let mut in_callout = false;
            for (line, plan) in self.doc.layout().lines.iter().enumerate() {
                if plan.block_index != block {
                    if in_callout {
                        break;
                    }
                    continue;
                }
                if plan
                    .decorations
                    .iter()
                    .any(|d| matches!(d, antheia_layout::Decoration::CalloutTitle(_)))
                {
                    in_callout = true;
                    continue;
                }
                if in_callout {
                    hidden.push(line);
                }
            }
        }
        self.doc.set_collapsed_lines(&hidden);
    }

    pub(crate) fn toggle_callout_at(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let y = f32::from(pos.y);
        let x = f32::from(pos.x);
        let Some(row) = self.rows.iter().find(|row| {
            row.plan.decorations.iter().any(|d| {
                matches!(d, antheia_layout::Decoration::CalloutTitle(_))
            }) && row.box_.contains_y(y)
                && x >= row.box_.text_left - 8.0
                && x <= row.box_.text_right()
        }) else {
            return false;
        };
        let block = row.plan.block_index;
        let now = std::time::Instant::now();
        if self.collapsed_callouts.remove(&block) {
            // 展开：行立刻回来（几何一次到位），内容在 `base` 里从底色中浮现。
            self.sync_collapsed_callouts();
            self.callout_fold = Some((block, true, now));
            self.callout_fold_task = None;
        } else {
            // 收起：先淡出（`fast`），播完再收高 —— 收高是几何变化，只做一次。
            self.callout_fold = Some((block, false, now));
            let revision = self.doc.revision();
            self.callout_fold_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(crate::motion::FAST).await;
                this.update(cx, |e, cx| {
                    e.callout_fold = None;
                    if e.doc.revision() == revision {
                        e.collapsed_callouts.insert(block);
                        e.sync_collapsed_callouts();
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
        true
    }

    /// 提示块折叠动效此刻的 `(块, 内容可见度 0..1)`；播完为 `None`。
    pub(crate) fn callout_fold_veil(&self) -> Option<(usize, f32)> {
        let (block, expanding, at) = self.callout_fold?;
        let now = std::time::Instant::now();
        if expanding {
            let t = crate::motion::progress(
                now - at,
                crate::motion::BASE,
                crate::motion::ease_in_out_cubic,
            );
            (t < 1.0).then_some((block, t))
        } else {
            let t = crate::motion::progress(now - at, crate::motion::FAST, crate::motion::ease_out);
            Some((block, 1.0 - t))
        }
    }
}
