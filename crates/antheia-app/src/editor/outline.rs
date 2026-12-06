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
    /// 判据与跳转锚点**同源**：标题越过视口上部三分之一线（
    /// `JUMP_ANCHOR_RATIO`）的那一节就是当前节。用户原话：
    /// 「全都改为中屏偏上」—— 点侧栏跳过去，标题正好落在 1/3 线上，
    /// 侧栏高亮的就该是被点的那一节。
    ///
    /// ## 早先的一个错误版本（「完整翻过」的由来）
    ///
    /// 上一版本意「文首贴顶、滚深后锚点生效」，写的是
    /// `min(锚点, 顶部 + 两行)`。但两项都随滚动量**同速增长**，
    /// min 永远取到「顶部 + 两行」—— 探针退化成「视口顶 + 56px」，
    /// 行为变回「标题完整翻过顶部才切」（用户报的就是它）。当时那条
    /// 测试只断言「滚下去之后高亮会前进」、没断言前进到第几节，
    /// 所以没抓住。教训：**两个同斜率的项取 min，等价于常数项取 min**，
    /// 想让某一项「后来居上」就不能让另一项跟着涨。
    ///
    /// 唯一的例外是文档最开头：目标节太靠前时物理上到不了 1/3 线
    /// （滚动被 0 挡住，标题停在视口顶），那一节的 1/3 线落在下一节
    /// 的内容里。末尾同理（滚动到 `scroll_max` 就停）。这两处**跳转后**
    /// 由 `outline_pin` 兜住：在落点没被滚动破坏之前，被点的那一节就是
    /// 当前节 —— 这样「从哪跳过来」和「高亮哪一节」不会分叉。
    pub(crate) fn update_active_outline(&mut self) {
        if self.outline.is_empty() {
            self.active_outline = None;
            return;
        }
        let now = f32::from(self.scroll.offset().y);
        let scrolled = -now - PAD_TOP;
        // 跳转落点钉住：偏移还在落点（或动画正朝落点去）→ 就是被点的
        // 那一节。用户一滚偏移就离开落点，这里自动失效、回退探针 ——
        // 不需要在滚轮 / 滚动条 / 方向键各挂一个「清钉住」的钩子。
        if let Some((pin_off, target)) = self.outline_pin {
            let at_target = (now - target).abs() <= 2.0;
            // 动画正朝落点去也算「就是被点的那一节」。中途偏移还没到
            // 目标，只看 `at_target` 会在滑动期间把钉住清掉、探针落到
            // 前一节 —— 动画跑完之后高亮就停在错误的章节上。（这条
            // 判定随平滑滚动一起删过一次，恢复动画时必须一起回来。）
            let settling = self
                .scroll_target
                .is_some_and(|t| (t - target).abs() <= 2.0);
            if (at_target || settling)
                && let Some(index) = self.outline.iter().position(|it| it.offset == pin_off)
            {
                self.active_outline = Some(index);
                return;
            }
            self.outline_pin = None;
        }
        // 探针 = 视口 1/3 线对应的内容坐标。
        //
        // `scrolled` 是「从文首往下滚了多少」的正数；`row_boxes` 把
        // `PAD_TOP` 加进了行坐标，所以上面要减掉它，换回 `y_of_line`
        // 那一套坐标系。加 2px 余量：跳转把标题正好放在 1/3 线上时，
        // 滚动动画的收敛尾巴 + gpui 内部对偏移的两位小数取整会留下
        // ±1px 左右的残差（实测 0.045px 就翻过车），「恰好压线」不该
        // 靠运气成立；2px 不到一行的十分之一，视觉无感。
        let probe = (scrolled + self.viewport_height * JUMP_ANCHOR_RATIO).max(0.0) + 2.0;
        // 取**最后一个已越过探针**的标题作为「当前章节」。
        //
        // 判据是「标题在探针上方」（含恰好在线上），等价于「读者已经
        // 读到这个标题之后的内容了」。大纲保持文档顺序、y 单调递增，
        // 线性扫即可，遇到第一个在线下的标题就停。
        let mut active: Option<usize> = None;
        for (i, item) in self.outline.iter().enumerate() {
            let Some(idx) = self.doc.line_index_of(item.offset) else {
                continue;
            };
            if self.doc.y_of_line(idx) <= probe {
                active = Some(i);
            } else {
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
        if let Some(root) = self.workspace_root.clone() {
            // 打开了文件夹：递归列整棵树，存**相对根**的路径（BACKLOG S6）。
            // 树形展示和搜索结果标题都只要相对那一段。
            self.files = antheia_io::list_markdown_files_recursive(&root);
            self.apply_file_order();
            // 折叠集合也顺手淘汰已消失的目录，避免无限增长
            let alive: std::collections::HashSet<std::path::PathBuf> = self
                .files
                .iter()
                .flat_map(|p| {
                    let mut acc = Vec::new();
                    let mut cur = p.parent();
                    while let Some(d) = cur
                        && !d.as_os_str().is_empty()
                    {
                        acc.push(d.to_path_buf());
                        cur = d.parent();
                    }
                    acc
                })
                .collect();
            self.collapsed_dirs.retain(|d| alive.contains(d));
            return;
        }
        if let Some(p) = self.path.clone() {
            let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
            self.files = antheia_io::list_markdown_files(&dir);
        }
        self.apply_file_order();
    }

    pub(super) fn apply_file_order(&mut self) {
        let root = self.workspace_root.as_deref().unwrap_or(std::path::Path::new(""));
        let order = &self.settings.file_order;
        let mut ranks = std::collections::HashMap::new();
        for (parent, names) in order {
            for (rank, name) in names.iter().enumerate() {
                ranks.insert(parent.join(name), rank);
            }
        }
        self.files.sort_by_cached_key(|path| {
            let rank = ranks.get(&root.join(path)).copied().unwrap_or(usize::MAX);
            (rank, path.to_string_lossy().to_lowercase())
        });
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
        self.outline_fold = Some((index, std::time::Instant::now()));
        cx.notify();
    }

    /// 打开文档时的**初始折叠**（Obsidian 观感）：把非祖先节收起。
    /// 「含更深标题的节」全部收起，只有 active（打开时是第一节）的
    /// 祖先链——包括它自己——保持展开。只播种一次，之后用户手动
    /// 折叠 / 展开不被滚动跟随打扰；编辑加删标题由
    /// `refresh_sidebar` 里的 retain 淘汰失效下标。
    pub(crate) fn seed_outline_autocollapse(&mut self) {
        self.collapsed_outline.clear();
        let n = self.outline.len();
        if n == 0 {
            return;
        }
        let active = self.active_outline.unwrap_or(0).min(n - 1);
        let mut keep = std::collections::HashSet::new();
        keep.insert(active);
        let mut level = self.outline[active].level;
        for i in (0..active).rev() {
            if self.outline[i].level < level {
                keep.insert(i);
                level = self.outline[i].level;
            }
        }
        for i in 0..n {
            let lv = self.outline[i].level;
            let has_deeper = (i + 1..n)
                .take_while(|&j| self.outline[j].level > lv)
                .next()
                .is_some();
            if has_deeper && !keep.contains(&i) {
                self.collapsed_outline.insert(i);
            }
        }
    }

    pub(super) fn insert_dropped_files(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        // 拖入 **.md 文件 → 打开为新标签**（Typora 式「拖文件就是打开」）；
        // 拖图片 → 插入引用；其它扩展名 → 插入链接。
        // 图片/链接走插入、.md 走打开：拖一个笔记进来，用户的意图是
        // 「看/编辑它」，不是「引用它」。
        let mut snippets = Vec::new();
        let mut opened_md = 0usize;
        for path in paths.paths() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            let is_md = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown"));
            if is_md {
                opened_md += 1;
                self.open_in_tab(path.clone(), cx);
                continue;
            }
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
        if snippets.is_empty() {
            if opened_md > 0 {
                cx.notify();
            }
            return;
        }
        if !self.is_editable() {
            return;
        }
        let text = snippets.join("\n");
        let range = self.doc.selection().range();
        self.doc.replace(range.start, range.end, &text);
        self.after_edit(cx);
    }
}
