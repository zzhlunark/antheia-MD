//! 源码模式的排版：原文按「段」（空行之后另起一段）切块，每段按行排成等宽着色文字。
//!
//! 段内容不变就复用，打字只重排光标所在的那一段；几何查询（点回、选区、光标）与渲染模式共用。

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

use antheia_typeset::{Cx, LaidBlock, Measure, Memo, Out, memo_key};

use crate::layout::{Laid, LayoutInput};

/// 把原文切成段：空行之后的第一行另起一段。返回各段的字节范围（不含段间的换行符）。
pub(crate) fn chunks(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut pos, mut prev_blank) = (0usize, 0usize, false);
    // 代码围栏里的空行不切：一段代码要整段着色、整段铺底。
    let mut fence: Option<&str> = None;
    for line in text.split('\n') {
        let blank = line.trim().is_empty();
        let lead = line.trim_start();
        let mark = lead.get(..3).filter(|m| *m == "```" || *m == "~~~");
        let opens = fence.is_none() && mark.is_some();
        if prev_blank && !blank && pos > start && fence.is_none() {
            out.push(start..pos - 1);
            start = pos;
        }
        match (fence, mark) {
            (None, Some(m)) if opens => fence = Some(m),
            (Some(open), Some(m)) if m == open && lead.trim_end().trim_start_matches(m).is_empty() => fence = None,
            _ => {}
        }
        prev_blank = blank;
        pos += line.len() + 1;
    }
    out.push(start..text.len());
    out
}

pub(crate) fn lay_out_source(input: &LayoutInput<'_>, measure: &mut dyn Measure, memo: &mut Memo, old: Option<&Laid>) -> Laid {
    let key = input.key;
    let reuse: HashMap<u64, Arc<LaidBlock>> =
        old.filter(|o| o.key == key).map(|o| o.blocks.iter().cloned().collect()).unwrap_or_default();
    memo.prepare(memo_key(|h| {
        for v in [key.width, key.base] {
            v.to_bits().hash(h);
        }
        input.theme.signature().hash(h);
        "source".hash(h);
    }));
    let token = |kind| (input.theme.token)(kind);
    let image_path = |_: &str| None;
    let toggled = Default::default();
    let colors = input.theme.colors();
    let mut cx = Cx {
        frame: measure,
        base: key.base,
        token: &token,
        surface: input.theme.surface,
        accent: input.theme.accent,
        colors,
        dark: input.theme.dark,
        images: input.images,
        image_path: &image_path,
        wanted: Vec::new(),
        memo,
        toggled: &toggled,
        text: String::new(),
        chars: 0,
        raw: None,
        cell: None,
        preedit: false,
        line_numbers: false,
        tall: key.tall,
        repeat: 0,
        toggles: HashMap::new(),
        bleed: (0.0, 0.0),
    };
    let text = input.buffer.text();
    let ranges = chunks(&text);
    let (mut blocks, mut tops, mut starts) = (Vec::new(), Vec::new(), Vec::new());
    let (mut y, mut chars) = (0.0f32, 0usize);
    for r in &ranges {
        let chunk = &text[r.clone()];
        let hash = memo_key(|h| ("source", chunk).hash(h));
        let laid = match reuse.get(&hash) {
            Some(b) => Arc::clone(b),
            None => {
                let mut out = Out::default();
                cx.text.clear();
                cx.chars = 0;
                cx.memo.take_touched();
                let flow = cx.source_lines(chunk, key.width, &mut out.items);
                Arc::new(LaidBlock::new(flow.height, out.items, out.anchors, cx.text.as_str().into(), cx.chars, cx.memo.take_touched()))
            }
        };
        starts.push(chars);
        chars += laid.chars;
        tops.push(y);
        y += laid.height;
        blocks.push((hash, laid));
    }
    cx.memo.sweep(blocks.iter().map(|(_, b)| &*b.memo));
    Laid { key, blocks, tops, starts, chars, ranges, height: y, live: None, upstream: None, phantom: None, phantom_preedit: None }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chunks_split_after_blank_lines() {
        let t = "# a\nb\n\nc\n\n\nd";
        let c = super::chunks(t);
        assert_eq!(c.iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(), vec!["# a\nb\n", "c\n\n", "d"]);
        assert_eq!(super::chunks(""), vec![0..0]);
        let t = "```\na\n\nb\n```\n\nc";
        assert_eq!(super::chunks(t).iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(), vec!["```\na\n\nb\n```\n", "c"]);
    }
}
