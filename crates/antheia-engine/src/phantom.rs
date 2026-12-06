//! 幽灵段落：只存在于编辑器里的一个空段落，不写进原文。
//!
//! Markdown 写不出「两个列表之间的空段落」：空行分不开列表，要分开只能塞进别的东西。在列表
//! 中间的空项上回车时，这一项从原文里删掉，光标落在列表断口处的幽灵段落上；排版时这个列表按
//! 断口拆成上下两段，中间空出一行。打第一个字时它才变成真的段落（`\n文字\n\n`，前后两段
//! 自然成为两个列表）；没打字就离开，它就消失，列表合回原样，文件里什么也没多出来。

use std::sync::Arc;

use antheia_md::{Block, Item};
use antheia_text::{Edit, EditKind, Selection, Transaction};
use antheia_typeset::{Cx, Env, LaidBlock, Out, margins};

use crate::Engine;

/// 排好的幽灵段落：原文位置（断口，即下半段第一项的行首）和光标框（内容坐标）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhantomSlot {
    pub at: usize,
    pub x: f32,
    pub y: f32,
    pub h: f32,
}

impl Engine {
    /// 当前的幽灵段落位置。
    pub fn phantom(&self) -> Option<usize> {
        self.phantom
    }

    /// 在列表中间的空项（原文 `line` 这一行）上回车：删掉这一项，光标落到断口的幽灵段落上。
    pub(crate) fn split_list_at(&mut self, line: std::ops::Range<usize>) {
        let end = (line.end + 1).min(self.buffer().len());
        let tx = Transaction::single(Edit::delete(line.start..end)).with_selection(Selection::caret(line.start));
        if self.apply(tx, EditKind::Other).is_some() {
            self.phantom = Some(line.start);
            self.buffer_mut().set_selection(Selection::caret(line.start));
        }
    }

    /// 在幽灵段落上输入（打字、粘贴、输入法组字）：它变成真的段落。返回写进去的文字的范围。
    pub(crate) fn type_into_phantom(&mut self, text: &str) -> Option<std::ops::Range<usize>> {
        let sel = self.buffer().selection();
        let at = self.phantom.filter(|&p| sel.is_empty() && sel.head == p && !text.is_empty())?;
        let body = format!("\n{text}\n\n");
        let caret = at + 1 + text.len();
        let tx = Transaction::single(Edit::insert(at, body)).with_selection(Selection::caret(caret));
        self.apply(tx, EditKind::Type)?;
        Some(at + 1..caret)
    }

    /// 在幽灵段落上按删除：不要这个断口了，光标到下一项开头。返回是否处理了。
    pub(crate) fn delete_phantom(&mut self) -> bool {
        let Some(at) = self.phantom.filter(|&p| self.buffer().selection().head == p) else { return false };
        self.phantom = None;
        let next = self.to_stop(at, Some(true));
        self.set_selection(Selection::caret(next));
        true
    }

    /// 删掉 `range` 后，两个列表之间的段落空了：合回幽灵段落，原文回到两个列表紧挨着的样子
    /// （不留几行空行把列表连成一个松散列表）。返回是否这样处理了。
    pub(crate) fn empty_to_phantom(&mut self, range: std::ops::Range<usize>) -> bool {
        if !self.live || self.source {
            return false;
        }
        let b = self.buffer();
        let no = b.line_of(range.start);
        let line = b.line_range(no);
        if range.end > line.end || b.line_of(range.end) != no {
            return false;
        }
        let mut rest = b.slice(line.clone()).into_owned();
        rest.replace_range(range.start - line.start..range.end - line.start, "");
        let whole = b.slice(line.clone());
        if !rest.trim().is_empty() || whole.trim().is_empty() || crate::stops::frame_len(&whole) > 0 {
            return false;
        }
        let top_item = |l: usize| {
            let t = b.slice(b.line_range(l)).into_owned();
            (!t.starts_with(char::is_whitespace) && crate::joins::list_item(&t)).then_some(())
        };
        let blank = |l: usize| b.slice(b.line_range(l)).trim().is_empty();
        let Some(above) = (0..no).rev().find(|&l| !blank(l)) else { return false };
        let Some(below) = (no + 1..b.line_count()).find(|&l| !blank(l)) else { return false };
        if top_item(above).is_none() || top_item(below).is_none() {
            return false;
        }
        let cut = b.line_range(above).end..b.line_range(below).start;
        let at = cut.start + 1;
        let tx = Transaction::single(Edit::replace(cut, "\n")).with_selection(Selection::caret(at));
        if self.apply(tx, EditKind::Delete).is_none() {
            return false;
        }
        self.phantom = Some(at);
        self.buffer_mut().set_selection(Selection::caret(at));
        true
    }

    /// 在幽灵段落上退格：不要这个断口了，光标回到上一项末尾。返回是否处理了。
    pub(crate) fn backspace_phantom(&mut self) -> bool {
        let Some(at) = self.phantom.filter(|&p| self.buffer().selection().head == p) else { return false };
        self.set_selection(Selection::caret(at.saturating_sub(1)));
        true
    }
}

/// 列表项内容在原文里的起点（相对顶层块）：第一段文字的位置。
fn item_start(item: &Item) -> Option<usize> {
    match item.blocks.first()? {
        Block::Paragraph(inline) | Block::Heading(_, inline) => Some(inline.source),
        _ => None,
    }
}

/// 把列表在 `at`（相对顶层块，下半段第一项的行首）处拆成上下两段；下半段沿用原文里的编号。
pub(crate) fn split(block: &Block, text: &str, at: usize) -> Option<(Block, Block)> {
    let Block::List(start, items) = block else { return None };
    let k = items.iter().position(|i| item_start(i).is_some_and(|s| s >= at))?;
    if k == 0 {
        return None;
    }
    let number = start.and_then(|first| {
        let line = text.get(at..)?.trim_start();
        let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
        Some(digits.parse().unwrap_or(first + k as u64))
    });
    Some((Block::List(*start, items[..k].to_vec()), Block::List(number, items[k..].to_vec())))
}

/// 排带断口的列表：上半段、幽灵段落（有组字时排出组字）、下半段。返回排版和幽灵段落的光标框
/// （相对块的左上角）。
pub(crate) fn lay_split(
    cx: &mut Cx<'_, '_>,
    (upper, lower): (&Block, &Block),
    at: usize,
    preedit: Option<&Arc<str>>,
    width: f32,
    env: Env,
) -> (LaidBlock, (f32, f32, f32)) {
    let base = cx.base;
    let mut out = Out::default();
    cx.text.clear();
    cx.chars = 0;
    cx.toggles.clear();
    cx.memo.take_touched();
    cx.raw = None;
    cx.cell = None;
    let para = Block::Paragraph(Default::default());
    let (_, upper_bottom) = margins(upper, base, false);
    let (para_top, para_bottom) = margins(&para, base, false);
    let (lower_top, _) = margins(lower, base, false);
    let mut y = cx.block(upper, 0.0, 0.0, width, env, &mut out).height;
    y += upper_bottom.max(para_top);
    let line_h = (base * 1.5).round();
    let mut h = line_h;
    let mut x = 0.0;
    if let Some(p) = preedit {
        let mut block = antheia_md::reveal::reveal("", Some(0), Some(p));
        if let Block::Paragraph(inline) = &mut block {
            inline.source = at;
        }
        let first = out.items.len();
        h = h.max(cx.block(&block, 0.0, y, width, env, &mut out).height);
        x = out.items[first..]
            .iter()
            .filter_map(|i| match i {
                antheia_typeset::Item::Text { x, span: Some(s), .. } => Some(x + s.advances.iter().sum::<f32>()),
                _ => None,
            })
            .fold(0.0, f32::max);
    }
    let caret_h = base * 1.4;
    let slot = (x, y + (line_h - caret_h) / 2.0, caret_h);
    y += h + para_bottom.max(lower_top);
    y += cx.block(lower, 0.0, y, width, env, &mut out).height;
    let mut laid = LaidBlock::new(y, out.items, out.anchors, cx.text.as_str().into(), cx.chars, cx.memo.take_touched());
    laid.scrolls = out.scrolls;
    laid.preview = out.preview;
    (laid, slot)
}
