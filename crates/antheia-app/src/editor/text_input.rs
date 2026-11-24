//! 输入法与 UTF-16 换算。
//!
//! ## 为什么 UTF-16 换算单独收拢
//!
//! 文档内部**一律用 UTF-8 字节偏移**（这是全项目的唯一坐标系），但
//! gpui / Windows 的 IME 接口用的是 **UTF-16 码元**。两套坐标之间
//! 必须精确换算，而中文是 1 个 UTF-16 码元 / 3 个 UTF-8 字节、emoji 是
//! 2 码元 / 4 字节 —— 一旦算错，候选窗会飘到别处，或者上屏时覆盖错字。
//!
//! 这里的每个函数都是一次坐标转换，值得放在一起对着看。
//!
//! ## 组字（marked text）的关键约束
//!
//! 组字期间**选区必须覆盖整个组字串**，不能塌成光标。塌成光标的话，
//! 下一次上屏会插到组字串**前面**，用户看到「nihao你好」。
//! 组字内部的真实光标另存 `marked_cursor`，只用于定位候选窗。

use super::*;
use antheia_doc::TableReplacement;

/// 把「系统给的 UTF-16 区间 / 组字区间 / 当前选区」解析成**文档字节区间**。
///
/// `range` 有值时一律以它为准（macOS / Linux 的后端会给明确的区间）。
/// `range = None`（**Windows 的后端组字与上屏都传 `None`**）时优先用
/// `marked`：组字区间是我们在组字开始时自己记下的，只有它知道
/// 「这次组字替换的是哪一段」。退而求其次才是选区 —— 而选区会被很多
/// 别的东西改动（点击、方向键、Ctrl+A……），一旦它不是组字区间，
/// 组字就会把无关的一大段替换掉。
///
/// 长文档里这个错位的后果是**灾难性**的：偏移一大，任何错位都会被
/// 钳到文末，于是「打一个拼音字母，后面的文字全部被替换」。
pub(crate) fn input_range(
    doc: &Document,
    range: Option<Range<usize>>,
    marked: Option<Range<usize>>,
) -> Range<usize> {
    if let Some(r) = range {
        let lo = r.start.min(r.end);
        let hi = r.start.max(r.end);
        return utf16_to_byte(doc, lo)..utf16_to_byte(doc, hi);
    }
    match marked {
        // 组字区间必须仍然合法：文档可能被别的路径改短过
        Some(m) if m.end <= doc.len() => m,
        _ => doc.selection().range(),
    }
}

/// 组字串写进文档后的**字节区间**，以及组字**内部**光标的位置。
///
/// `start` 是组字串在文档里的字节起点；`selected` 是系统给的
/// 「组字串内部的选区」（UTF-16，**相对于 `new_text`**）。
///
/// 抽成纯函数是因为这里出过一次很严重的坐标错误：把**文档字节偏移**
/// （`start`）与**组字串内部的 UTF-16 下标**（`selected`）相加，再当成
/// 文档的 UTF-16 下标去换算。长文档里那个值会越过文末被钳住，于是选区
/// 变成「组字串起点 → 文末」，下一个拼音字母就把后面全部替换掉了。
/// 纯函数才能被单测钉死。
pub(crate) fn marked_span(
    start: usize,
    new_text: &str,
    selected: Option<Range<usize>>,
) -> (Range<usize>, Option<usize>) {
    let span = start..start + new_text.len();
    // 组字内部的光标：`selected` 是**子串内部**的坐标，先换算成
    // `new_text` 里的字节偏移，再加上组字串在文档里的起点。
    let cursor = selected.map(|sr| start + utf16_offset_in(new_text, sr.end.max(sr.start)));
    (span, cursor)
}

/// UTF-16 下标 → **某一段子串内部**的字节偏移。
///
/// 与 [`utf16_to_byte`] 的区别：那个是**文档**坐标，这个只在子串内部换算。
/// 组字串的「内部光标」就是这种坐标 —— 两者混用是上面那个坑的根源。
pub(crate) fn utf16_offset_in(text: &str, unit: usize) -> usize {
    let mut remaining = unit;
    for (i, ch) in text.char_indices() {
        let n = ch.len_utf16();
        if remaining < n {
            return i;
        }
        remaining -= n;
    }
    text.len()
}

/// 字节偏移 ↔ UTF-16 下标。IME 只认 UTF-16，这是唯一的转换点。
///
/// ## 这两个函数在 IME 的**每次**回调里都要跑
///
/// 组字期间 gpui 的 Windows 后端会向我们要
/// `marked_text_range()` / `selection_range()` / `bounds_for_range()`，
/// 一次组字更新至少 4 次。它们原先的实现是**线性扫描 rope**：
///
/// - `byte_to_utf16`：`rope.byte_slice(..byte).chars()...sum()`
///   —— 从**文档头**遍历到目标位置
/// - `utf16_to_byte`：`for ch in rope.chars()`
///   —— 遍历**整条 rope**直到耗尽 unit 数
///
/// 实测（`examples/ime_conv_cost.rs`）20000 行文档、光标在文档中部：
///
/// | | 6k 行 | 12k 行 | 20k 行 |
/// |---|---:|---:|---:|
/// | `byte_to_utf16` | 95µs | 191µs | **324µs** |
/// | `utf16_to_byte` | 51µs | 100µs | **164µs** |
///
/// 一次组字更新 ≈ 324 + 184 = 500µs，全部花在「把光标位置换算给输入法」。
/// 用户的表现就是「一打中文，光标打完字要顿一下才往下走」——
/// 顿的不是排版，是这两个换算。
///
/// ## 改法
///
/// 用 ropey 的 `char` 索引进：`byte → char` 由 ropey 自己按树走（O(log n)），
/// 剩下的只是「数小数字 UTF-16 长度」。对 BMP 字符（中文全在内）
/// 这一步是 O(1) 的恒等式；只有 emoji 等代理对才需要真扫。
///
/// ⚠️ 语义必须逐字符对齐，新增 `ime_conversion_tests`（7 条）钉住：
/// 边界、代理对（😀 占 2 unit）、组合重音、越界钳制、来回往返一致。
pub fn byte_to_utf16(doc: &Document, byte: usize) -> usize {
    let rope = doc.rope();
    let byte = byte.min(rope.len_bytes());
    // ropey 的 char 索引自带树查找；比从文档头线性数快一个数量级。
    // 这里**不能**写成 `slice(..byte)` —— ropey 的 slice 收 char 下标，
    // 拿字节下标喂它，一遇中文就 `end > len_chars()` 直接 panic
    // （崩在 IME 回调里，观感是「一打中文输入法就没反应」）。
    let ch = rope.byte_to_char(byte);
    rope.char_to_utf16_cu(ch)
}

pub fn utf16_to_byte(doc: &Document, unit: usize) -> usize {
    let rope = doc.rope();
    // 同样是树查找。原先它 `for ch in rope.chars()` 从文档头一路数到
    // 目标 unit —— 20k 行上 164µs，而 IME 每次组字更新都要问一次。
    let cu = unit.min(rope.len_utf16_cu());
    let ch = rope.utf16_cu_to_char(cu).min(rope.len_chars());
    rope.char_to_byte(ch).min(rope.len_bytes())
}

impl EntityInputHandler for Editor {
    /// 系统要「某个 UTF-16 区间的文本」。
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let lo = range_utf16.start.min(range_utf16.end);
        let hi = range_utf16.start.max(range_utf16.end);
        let a = utf16_to_byte(&self.doc, lo);
        let b = utf16_to_byte(&self.doc, hi);
        *adjusted_range = Some(a..b);
        Some(self.doc.slice(a..b))
    }

    /// 当前选区（UTF-16）。
    ///
    /// 组字期间报**组字串内部的光标**（塌成一个点），候选窗才会跟着拼音框
    /// 里的光标走。这里报什么**不影响替换区间** —— 替换区间一律由
    /// [`input_range`] 从 `marked` 取（Windows 的后端组字与上屏都传 `None`）。
    /// 早先这里报的是组字区间，与替换区间同源，于是「选区被谁改了」
    /// 就等于「替换哪里」—— 那正是长文档里「拼音把后面全部替换掉」的来源。
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some(m) = self.marked.clone() {
            let at = self.marked_cursor.unwrap_or(m.start).clamp(m.start, m.end);
            let unit = byte_to_utf16(&self.doc, at);
            return Some(UTF16Selection {
                range: unit..unit,
                reversed: false,
            });
        }
        let r = self.doc.selection().range();
        Some(UTF16Selection {
            range: byte_to_utf16(&self.doc, r.start)..byte_to_utf16(&self.doc, r.end),
            reversed: false,
        })
    }

    /// 组字串所在的 UTF-16 区间。返回 `None` 表示「当前没有组字」。
    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let m = self.marked.clone()?;
        Some(byte_to_utf16(&self.doc, m.start)..byte_to_utf16(&self.doc, m.end))
    }

    /// 组字结束（上屏、**取消**、焦点转移都会走到这里）。
    ///
    /// 清 `marked` 是**必须**的：gpui 的 Windows 后端用
    /// `marked_text_range().is_some()` 判断「正在组字」，判断为真时会把
    /// 所有按键转交给输入法 —— 于是 Ctrl+Z、Ctrl+A、Delete 全部失灵，
    /// 用户只能关窗口。上游没有处理 `WM_IME_ENDCOMPOSITION`，
    /// 所以取消组字那条路没人通知我们（见 `vendor/gpui/PATCH.md`）。
    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            self.doc.cancel_undo_group();
            self.after_edit(cx);
        }
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        cx.notify();
    }

    /// **提交文本**（普通按键与输入法上屏都走这里）。
    ///
    /// `range = None` 时替换**组字区间**（没有组字才退到选区）——
    /// 见 [`input_range`]。
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 阅读模式不接受任何输入
        if !self.is_editable() {
            return;
        }
        // 裁剪模式（F-07）吞掉一切输入：这里走的是 IME / 普通打字路径，
        // 不经过 `handle_key` 的守卫 —— 裁剪期间打字会让段内容与裁剪
        // 状态脱钩，直接不进。
        if self.image_crop.is_some() {
            return;
        }
        // **先解析区间，再清 `marked`** —— 顺序不能反，`input_range` 要读它。
        //
        // `marked` 还要做**过期校验**：区间内容若已不是当时的组字串，
        // 或选区不再覆盖该区间（正常组字期间选区 == 组字区间，是我们
        // 自己在 `replace_and_mark` 里设的）—— 都说明组字已失效（上次
        // 组字被打断 / 文档被改动），回落到选区。否则新字符会插到
        // **旧组字位置**，观感是「光标不动 / 跳回」。
        let marked = match (&self.marked, &self.marked_text) {
            (Some(r), Some(t))
                if self.doc.source_range(r.clone()).as_ref() == t.as_str()
                    && self.doc.selection().range() == *r =>
            {
                self.marked.clone()
            }
            _ => None,
        };
        let was_marked = marked.is_some();
        let r = input_range(&self.doc, range, marked);
        self.marked = None;
        self.marked_text = None;
        self.marked_cursor = None;
        let normalized;
        let text = if text.contains('\r') {
            normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            normalized.as_str()
        } else {
            text
        };
        if was_marked || self.view_mode == ViewMode::Split {
            if self.doc.replace(r.start, r.end, text) {
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
            return;
        }
        if text.is_empty() {
            if self.doc.delete_text(r) {
                self.after_edit(cx);
            }
            self.doc.end_undo_group();
            cx.notify();
            return;
        }
        match self.doc.replace_table_selection(&r, text) {
            TableReplacement::Outside => {}
            TableReplacement::Protected => {
                self.doc.end_undo_group();
                return;
            }
            TableReplacement::Applied { changed, .. } => {
                self.doc.end_undo_group();
                if changed {
                    self.after_edit(cx);
                } else {
                    cx.notify();
                }
                return;
            }
        }

        // ── 表格吸收保护 ─────────────────────────────────────
        //
        // GFM 会把紧跟表格行的非空行吸收成新表格行：光标在表格后的
        // 空行上打字，那个字会贴上表格最后一行、整行被渲染进表格。
        // 先垫一个空行再插入 —— 表格与新文字各自成块（Typora 同款）。
        // 自动配对 / 智能引号都在这之后：无论最终插入的是什么，都得
        // 先过这道保护。
        if self.view_mode == ViewMode::Edit
            && !text.starts_with('\n')
            && self.doc.table_absorbs_at(r.start)
        {
            let mut guarded = String::with_capacity(1 + text.len());
            guarded.push('\n');
            guarded.push_str(text);
            self.doc.replace(r.start, r.end, &guarded);
            let caret = r.start + guarded.len();
            self.doc.set_selection_raw(Selection {
                anchor: caret,
                head: caret,
            });
            self.doc.end_undo_group();
            self.after_edit(cx);
            return;
        }

        // ── 自动配对 / 智能引号 ────────────────────────────────
        //
        // 组字上屏已经走直接替换，不参与配对。
        //
        // 接受**单个字符**，ASCII 与全角都算 —— 微信输入法的全角括号
        // （`（）「」《》【】`）是直接上屏的、不走组字，所以能到这里。
        // 多字符输入（粘贴、输入法整词上屏）一律不配对。
        if self.auto_pair_enabled() {
            if let Some(typed) = single_char(text) {
                let prev = self.char_before(r.start);
                let next = self.char_at(r.end);
                let has_sel = !r.is_empty();
                if let Some(p) = crate::auto_pair::pairing(typed, next, has_sel) {
                    // `insert` 已经是完整的 `()`，不要再拼 typed。
                    self.doc.replace(r.start, r.end, p.insert);
                    let caret = r.start + p.caret;
                    self.doc.set_selection_raw(Selection {
                        anchor: caret,
                        head: caret,
                    });
                    self.doc.end_undo_group();
                    self.after_edit(cx);
                    return;
                }
                // ── 敲右半边：越过已有的那一个，不要再插一个 ──
                //
                // 没有这一段，`(x)` 会变成 `(x))`：补全给了 `()`，
                // 用户敲 `)` 想确认闭合，结果光标前面又多插了一个。
                // 中文全角括号同理（`（）` 变 `（））`）。
                if crate::auto_pair::should_skip_closing(typed, next) {
                    let caret = r.end + typed.len_utf8();
                    self.doc.set_selection_raw(Selection {
                        anchor: caret,
                        head: caret,
                    });
                    // 光标移动不是编辑：不调 after_edit，但要重绘
                    self.reset_caret_blink();
                    self.scroll_caret_into_view(cx);
                    cx.notify();
                    return;
                }
                // 只有**半角**引号需要猜左右；全角的由 `pairing` 处理了
                if let Some(q) = crate::auto_pair::smart_quote(typed, prev)
                    && self.smart_quote_allowed(r.start)
                {
                    let mut s = String::with_capacity(4);
                    s.push(q);
                    self.doc.replace(r.start, r.end, &s);
                    self.doc.end_undo_group();
                    self.after_edit(cx);
                    return;
                }
            }
        }

        // ── 智能标点 ────────────────────────────────
        //
        // 放在 `auto_pair` **之前**。理由：`smart_quote` 会把 `"` 换成单个
        // 弯引号（`“` 或 `”`），而中文写作想要的是**一对**。让智能标点
        // 先看到原始的 `"`，它能在中文上下文里直接给一对；非中文上下文
        // 返回 false，控制权交回 `auto_pair`，行为与以前完全一致。
        //
        // `--` / `...` 同理：它们不需要配对，但必须在原始源码上判断。
        if let Some(typed) = single_char(text)
            && self.apply_smart_punct(typed, r.start, cx)
        {
            return;
        }

        self.doc.replace(r.start, r.end, text);
        self.doc.end_undo_group();
        self.after_edit(cx);
    }

    /// **组字中**。
    ///
    /// 关键：插入组字串之后，**选区要覆盖整个组字串**，而不是塌成光标。
    /// 塌成光标的话，下一次上屏会插到组字串**前面**，用户看到的就是
    /// 「nihao你好」。组字**内部**的光标另存 `marked_cursor`，只用于定位
    /// 候选窗（把它设成选区会让上屏只替换掉一半拼音）。
    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_editable() {
            return;
        }
        if new_text.is_empty() {
            self.unmark_text(window, cx);
            return;
        }
        let began = self.marked.is_none();
        let r = input_range(&self.doc, range_utf16, self.marked.clone());
        if began {
            self.doc.begin_undo_group();
        }
        let table_edit = if began && self.view_mode == ViewMode::Edit {
            self.doc.replace_table_selection(&r, new_text)
        } else {
            TableReplacement::Outside
        };
        let inserted = match table_edit {
            TableReplacement::Applied { inserted, .. } => inserted,
            TableReplacement::Protected => {
                self.doc.end_undo_group();
                return;
            }
            TableReplacement::Outside => {
                let start = if self.view_mode == ViewMode::Edit && self.doc.table_absorbs_at(r.start) {
                    self.doc.replace(r.start, r.end, &format!("\n{new_text}"));
                    r.start + 1
                } else {
                    self.doc.replace(r.start, r.end, new_text);
                    r.start
                };
                start..start + new_text.len()
            }
        };
        let composed = self.doc.source_range(inserted.clone()).into_owned();
        let (_, cursor) = marked_span(inserted.start, &composed, new_selected_range);
        // 记下组字串本身，供上屏时做过期校验
        self.marked_text = Some(composed);
        self.marked_cursor = cursor;
        // 选区覆盖整个组字串：上屏时整段替换掉它
        self.doc.set_selection_raw(Selection {
            anchor: inserted.start,
            head: inserted.end,
        });
        self.marked = Some(inserted);
        self.after_edit(cx);
    }

    /// **IME 候选窗定位**：返回某个 UTF-16 区间在屏幕上的矩形。
    ///
    /// 之前这里是 `element_bounds.origin` + 零尺寸的占位实现 ——
    /// 于是候选窗被定位到内容区左上角，与光标无关。
    /// Windows 上 gpui 用它的 `origin + height/2` 去调
    /// `ImmSetCandidateWindow` / `ImmSetCompositionWindow`，
    /// 所以这里必须给出**光标真实的矩形**。
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let byte = utf16_to_byte(&self.doc, range_utf16.start);
        if self.view_mode == ViewMode::Split {
            Some(self.source_caret_rect(byte, window))
        } else {
            self.caret_rect_at(byte)
        }
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = if self.view_mode == ViewMode::Split {
            self.source_offset_for_point(point, window)?
        } else {
            self.doc.selection().head
        };
        Some(byte_to_utf16(&self.doc, byte))
    }
}

/// 自动配对只在「用户敲下**恰好一个字符**」时生效。
///
/// 排除多字符输入（粘贴、输入法上屏的整词）：
/// 粘贴 `(` 进来不应该凭空多出一个 `)`。
///
/// **不限于 ASCII** —— 全角括号 `（）「」《》` 同样是单字符、同样该配对。
/// 微信输入法把全角标点直接上屏（不走组字），所以能到这里。
pub(crate) fn single_char(text: &str) -> Option<char> {
    let mut it = text.chars();
    let c = it.next()?;
    if it.next().is_some() {
        return None;
    }
    Some(c)
}
