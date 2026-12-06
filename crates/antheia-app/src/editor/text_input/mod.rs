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

mod handler;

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

impl Editor {
    /// 输入法候选窗贴的位置（字节）：组字中是组字串内部的光标（没报就是
    /// 组字串开头），否则是选区起点 —— 与 `selected_text_range` 报给系统的
    /// 同一个点，绘制端据此判断「候选窗该不该挪」。
    pub(crate) fn ime_anchor(&self) -> usize {
        match &self.marked {
            Some(m) => self.marked_cursor.unwrap_or(m.start).clamp(m.start, m.end),
            None => self.doc.selection().range().start,
        }
    }

    /// 屏幕上的光标该画在哪（字节）。组字中选区覆盖整个组字串（上屏时
    /// 整段替换要靠它），但光标应在组字串**内部**的光标处，没报就在末尾
    /// —— 画在选区头上会让左右移动拼音光标时屏幕上的光标纹丝不动。
    pub(crate) fn caret_offset(&self) -> usize {
        match &self.marked {
            Some(m) => self.marked_cursor.unwrap_or(m.end).clamp(m.start, m.end),
            None => self.doc.selection().head,
        }
    }

    /// 正在组字的区间（且仍与选区一致，过期的不算）。组字串画下划线、
    /// 不画选区底色。
    pub(crate) fn preedit_range(&self) -> Option<Range<usize>> {
        self.marked
            .clone()
            .filter(|m| self.doc.selection().range() == *m)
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
