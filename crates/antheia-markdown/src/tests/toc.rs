//! `[toc]` 自动目录标记的识别。
//!
//! 这里最要紧的是**判定要严格**：`[toc]` 也可能是正文里的一句说明，
//! 多一个字都不能当成目录 —— 否则用户的文字会被悄悄换成目录。

use super::*;

fn kinds(src: &str) -> Vec<BlockKind> {
    parse(src)
        .blocks
        .iter()
        .map(|b| b.kind.clone())
        .collect()
}

#[test]
fn a_lone_toc_line_becomes_a_toc_block() {
    let k = kinds("[toc]\n\n# 标题\n");
    assert!(
        k.iter().any(|k| matches!(k, BlockKind::Toc)),
        "`[toc]` 独立成段时应当识别成目录块，实际: {k:?}"
    );
}

#[test]
fn toc_is_case_insensitive() {
    for src in ["[TOC]\n\n# 标题\n", "[Toc]\n\n# 标题\n"] {
        assert!(
            kinds(src).iter().any(|k| matches!(k, BlockKind::Toc)),
            "{src:?} 应当识别成目录块"
        );
    }
}

/// **不是目录的几种情况** —— 这一组才是关键。
#[test]
fn ordinary_text_is_not_a_toc() {
    for src in [
        "说 明 见 [toc] 一节。",   // 句中出现
        "[toc] 是什么意思？",      // 后面还有字
        "这里的 `[toc]` 是标记",    // 行内代码里
    ] {
        assert!(
            !kinds(src).iter().any(|k| matches!(k, BlockKind::Toc)),
            "{src:?} 不该被当成目录"
        );
    }
}

#[test]
fn is_toc_line_trims_whitespace() {
    assert!(is_toc_line("[toc]"));
    assert!(is_toc_line("  [toc]  "));
    assert!(is_toc_line("[TOC]"));
    assert!(!is_toc_line("[toc] x"));
    assert!(!is_toc_line("x [toc]"));
    assert!(!is_toc_line(""));
    assert!(!is_toc_line("[toc"));
}

/// 目录块的 `src` 仍覆盖原文 —— 编辑、删除、保存都要正常。
#[test]
fn the_toc_block_still_owns_its_source_bytes() {
    let src = "前文。\n\n[toc]\n\n# 标题\n";
    let doc = parse(src);
    let b = doc
        .blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::Toc))
        .expect("应当有目录块");
    // 块的 `src` 含结尾换行（本项目的一致约定，见 fill_gaps）
    assert_eq!(src.get(b.src.clone()), Some("[toc]\n"));
}
