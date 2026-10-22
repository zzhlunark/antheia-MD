//! 大纲高亮、侧栏折叠、侧栏宽度拖动、拖入文件。
//!
//! ## 大纲高亮的判据
//!
//! 不是「哪个标题刚好在最顶上」，而是**视口上部三分之一处**落在哪一节。
//! 按「最顶上」算的话，读者已经在新章节里读到一半了，侧栏还停在上一节 ——
//! 因为那个标题还没滚出屏幕顶端。
//!
//! 取 1/3 而不是正中：与跳转锚点 `JUMP_ANCHOR_RATIO` 用同一个比例，
//! 跳过去之后高亮的正好是被点的那一节，两处行为一致。

use super::*;

impl Editor {
    /// 重建侧栏需要的数据：同目录的 md 文件 + 本文档大纲。
    ///
    /// 大纲跟着文档走，每次内容变化后刷新；文件列表只在打开文件时刷新。
    /// 当前应当高亮的大纲项。
    ///
    /// 判据是**视口上部三分之一处**所在的那一行属于哪一节，而不是
    /// 「哪个标题刚好在最顶上」。
    ///
    /// 用户原话：「自动同步侧栏章节也一样，应该超过中上方就显示为对应的
    /// 章节了，而不是只有在最上方才显示那个章节」。按「最顶上」算的话，
    /// 读者明明已经在新章节里读到一半了，侧栏还停在上一节 —— 因为那个
    /// 标题还没滚出屏幕顶端。
    ///
    /// 用 1/3 而不是正中：与跳转锚点（`JUMP_ANCHOR_RATIO`）取同一个比例，
    /// 跳转过去后高亮的正好是被点的那一节，两处行为一致。
    pub(crate) fn update_active_outline(&mut self) {
        if self.outline.is_empty() {
            self.active_outline = None;
            return;
        }
        // 探针 = 视口里**与跳转锚点同一个位置**对应的内容坐标。
        //
        // ## 为什么必须和 `JUMP_ANCHOR_RATIO` 一致
        //
        // 点侧栏某个标题 → 跳转把那个标题放在视口 1/3 处。如果高亮的
        // 判断用的是别的位置，跳完之后高亮的就不是刚点的那一节 ——
        // 用户报的「跳转和侧栏识别的高度判定不一致」正是这个。
        //
        // ## 但文首要特殊处理
        //
        // 文档刚打开、还没滚过时，1/3 处的探针可能已经在第 3、4 个标题
        // 下面了（章节短的时候尤其明显 —— 每节只有四行时 1/3 就跨过去
        // 两三节）。这时高亮不该是「视口 1/3 处那一节」，而该是第一节：
        // 读者还没开始读，凭什么跳过去。
        //
        // 所以探针取「锚点位置」与「顶部 + 两行」中**更靠上**的那个：
        // 文首时后者胜出（探针贴着顶部，高亮第一节），滚到足够深之后
        // 前者胜出（锚点生效），两者在交接处连续。
        //
        // `scroll.offset().y` 是 `[-max, 0]` 的平移量，取负得正距离；
        // `row_boxes` 把 `PAD_TOP` 加进了行坐标，所以这里要减掉它，
        // 换回 `y_of_line` 用的那一套坐标系。
        let scrolled = -f32::from(self.scroll.offset().y) - PAD_TOP;
        let anchor = scrolled + self.viewport_height * JUMP_ANCHOR_RATIO;
        let near_top = scrolled + self.doc.single_line_height_of(0) * 2.0;
        let probe = anchor.min(near_top).max(0.0);
        // 取**最后一个 y 还没越过探针**的标题作为「当前章节」。
        //
        // 注意判据是「标题在探针**上方**」，等价于「读者已经读到这个标题
        // 之后的内容了」。所以文首时探针虽然位于第一节之下，只要第一节
        // 的 y 不大于探针它就成立 —— 这正是我们想要的：一打开文档就
        // 高亮第一节，而不是因为它「还没滚到最顶上」而空着。
        //
        // 大纲保持文档顺序，y 单调递增，线性扫即可。
        let mut active: Option<usize> = None;
        for (i, item) in self.outline.iter().enumerate() {
            let Some(idx) = self.doc.line_index_of(item.offset) else {
                continue;
            };
            if self.doc.y_of_line(idx) <= probe {
                active = Some(i);
            } else {
                // 遇到第一个「在探针下方」的标题就停 —— 它是下一节。
                break;
            }
        }
        // 探针连第一节都没到（文档很短、或刚打开还没排版）→ 高亮第一节。
        self.active_outline = active.or(if self.outline.is_empty() { None } else { Some(0) });
    }

    pub fn refresh_sidebar(&mut self) {
        self.outline = self.doc.outline();
        // 标题编辑/删除后，丢弃已经不存在的折叠项，避免集合无限增长。
        self.collapsed_outline.retain(|&i| i < self.outline.len());
        if let Some(p) = self.path.clone() {
            let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
            let name = p.file_name().map(|f| f.to_os_string());
            let mut files = antheia_io::list_markdown_files(&dir);
            // 当前文件排到最前（和 Typora 一样，打开的就在顶部）
            if let Some(n) = name {
                files.sort_by_key(|f| (f.file_name() != Some(n.as_os_str()), f.clone()));
            }
            self.files = files;
        }
    }

    /// 把侧栏宽度夹进合法范围。
    ///
    /// 单独抽成一个函数是因为它有两个入口：**读配置**（`new` 里，配置可能
    /// 是手改的）和**拖拽**（鼠标可以甩出窗口，`pos.x` 会是很大/很小的数）。
    /// 两处各写一遍 `.clamp()` 的话，迟早有一处忘记 —— 而忘了的那一处
    /// 会让 `sidebar_w` 变成 0 或几万，下一个 `area_w` 就跟着崩。
    pub fn clamp_sidebar_w(w: f32) -> f32 {
        // NaN 也是配置里可能出现的东西（`"sidebar_w": null` 反序列化失败
        // 会走 default，但 `"NaN"` 在某些 JSON 实现里是合法数字）。
        // clamp 对 NaN 返回 NaN，所以先兜一手。
        if !w.is_finite() {
            return SIDEBAR_W;
        }
        w.clamp(SIDEBAR_W_MIN, SIDEBAR_W_MAX)
    }

    /// 开始拖侧栏边缘。返回 `false` 表示当前不该拖（侧栏没开）。
    ///
    /// 命中的是**拖拽条这一整条**（6px 宽、侧栏那么高），不是「离边缘
    /// 若干像素内」：后者要拿窗口坐标和侧栏几何去算，而侧栏的几何只有
    /// 布局期知道，事件期没有 —— 用元素自己的 `on_mouse_down` 才是唯一
    /// 不引入第二套坐标的写法。代价是拖到侧栏外面（正文上）之后要靠
    /// body 层的兜底 `on_mouse_up` 收尾（见 `render`）。
    pub fn begin_sidebar_resize(&mut self, pos: Point<Pixels>) -> bool {
        if !self.sidebar {
            return false;
        }
        self.sidebar_resize = Some(SidebarResize {
            start_x: f32::from(pos.x),
            start_w: self.sidebar_w,
        });
        // 拖侧栏时不能同时拖选正文：两者都挂在 mouse_move 上，不互斥
        // 的话拖侧栏会顺手把选区从头拖到尾（`dragging` 只在正文块的
        // mouse_down 里置位，正常也不会同时为真，这里防御一手）。
        self.dragging = false;
        true
    }

    /// 拖侧栏边缘：按**相对锚点的总位移**算宽度，不累加。
    pub fn update_sidebar_resize(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(resize) = self.sidebar_resize else { return };
        let w = Self::clamp_sidebar_w(resize.start_w + f32::from(pos.x) - resize.start_x);
        // 0.5px 以下不重排：`render` 里同步排版条件是 `> 0.5`，这里先挡一道，
        // 免得每个 mouse_move 都 notify 一次、整篇重排但宽度没变。
        if (w - self.sidebar_w).abs() > 0.5 {
            self.sidebar_w = w;
            cx.notify();
        }
    }

    /// 是否正在拖侧栏边缘（测试与调试用）。
    pub fn in_sidebar_resize(&self) -> bool {
        self.sidebar_resize.is_some()
    }

    /// 松手：结束拖拽并**持久化**。
    ///
    /// 只在松手时写盘，拖拽过程里不写 —— 每移动一像素写一次
    /// `settings.json`（含 fsync）会把拖动拖成 PPT。
    pub fn end_sidebar_resize(&mut self) {
        if self.sidebar_resize.take().is_none() {
            return;
        }
        if (self.settings.sidebar_w - self.sidebar_w).abs() > 0.5 {
            self.settings.sidebar_w = self.sidebar_w;
            crate::session::save(&self.settings);
        }
    }

    pub(super) fn outline_item_hidden(&self, index: usize) -> bool {
        let level = self.outline.get(index).map(|x| x.level).unwrap_or(1);
        let mut parent = index;
        while parent > 0 {
            parent -= 1;
            let Some(item) = self.outline.get(parent) else { continue };
            if item.level < level {
                return self.collapsed_outline.contains(&parent)
                    || self.outline_item_hidden(parent);
            }
        }
        false
    }

    pub(crate) fn visible_outline_row(&self, index: usize) -> Option<usize> {
        if self.outline.is_empty() || index >= self.outline.len() {
            return None;
        }
        let mut target = index;
        while self.outline_item_hidden(target) {
            let level = self.outline[target].level;
            let parent = (0..target)
                .rev()
                .find(|&i| self.outline[i].level < level)?;
            target = parent;
        }
        Some((0..=target).filter(|&i| !self.outline_item_hidden(i)).count().saturating_sub(1))
    }

    pub(super) fn toggle_outline_collapsed(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.collapsed_outline.insert(index) {
            self.collapsed_outline.remove(&index);
        }
        cx.notify();
    }

    pub(super) fn insert_dropped_files(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let mut snippets = Vec::new();
        for path in paths.paths() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            let path_text = path.to_string_lossy().replace('\\', "/");
            let is_image = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg")
            });
            snippets.push(if is_image {
                format!("![{name}]({path_text})")
            } else {
                format!("[{name}]({path_text})")
            });
        }
        if snippets.is_empty() || !self.is_editable() {
            return;
        }
        let text = snippets.join("\n");
        let range = self.doc.selection().range();
        self.doc.replace(range.start, range.end, &text);
        self.after_edit(cx);
    }
}
