//! `layout_document` 的基础单测：共用构造器与按主题分的子模块。

use super::*;

mod code;
mod index_mapping;
mod lines;
mod stripping;

fn params() -> LayoutParams {
    LayoutParams {
        content_width: 600.0,
        ..Default::default()
    }
}

/// 排一条源码（单行），返回第一行的计划。
fn plan(src: &str) -> LinePlan {
    let doc = antheia_markdown::parse(src);
    layout_document(src, &doc, &params(), None, false)
        .lines
        .remove(0)
}

fn plan_active(src: &str) -> LinePlan {
    let doc = antheia_markdown::parse(src);
    layout_document(src, &doc, &params(), Some(0), false)
        .lines
        .remove(0)
}

/// 坐标映射的往返不变量：`text_index(src_index(i)) == i`。
/// 这条不成立，光标就会在某些字符上「跳」或「卡住」。
fn check_roundtrip(l: &LinePlan) {
    for i in 0..=l.text.len() {
        if !l.text.is_char_boundary(i) {
            continue;
        }
        let s = l.src_index(i);
        assert_eq!(l.text_index(s), i, "src={:?} i={} plan={:?}", l.src, i, l);
    }
}
