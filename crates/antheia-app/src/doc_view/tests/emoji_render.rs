//! emoji 短码替换后 run 长度的重新分配。

use super::*;

fn run(len: usize) -> TextRun {
    TextRun {
        len,
        font: gpui::Font {
            family: "mono".into(),
            features: gpui::FontFeatures::default(),
            fallbacks: None,
            weight: gpui::FontWeight::default(),
            style: gpui::FontStyle::Normal,
        },
        color: gpui::black().into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn total(runs: &[TextRun]) -> usize {
    runs.iter().map(|r| r.len).sum()
}

fn hits_of(old: &str) -> Vec<(usize, usize, usize)> {
    crate::emoji::spans(old)
        .into_iter()
        .map(|(s, l, e)| (s, l, e.len()))
        .collect()
}

/// 短码在 run **内部**：只有那个 run 变短。
#[test]
fn a_shortcode_only_shortens_the_run_containing_it() {
    let old = "abc :smile: def";
    let new = crate::emoji::replace(old).unwrap();
    let out = rescale_runs(vec![run(11), run(4)], &hits_of(old), old);
    assert_eq!(out.len(), 2, "run 条数不变");
    assert_eq!(out[0].len, 8, "短码之前的 4 字节 + `😄` 4 字节");
    assert_eq!(out[1].len, 4, "短码之后的文字一个字节都不动");
    assert_eq!(total(&out), new.len());
}

/// 短码**跨** run 边界：整体归前一个 run 的尾巴。
#[test]
fn a_shortcode_straddling_two_runs_is_not_lost() {
    let old = "abc :smile: def";
    let new = crate::emoji::replace(old).unwrap();
    // 切点故意落在短码中间
    let out = rescale_runs(vec![run(6), run(3), run(6)], &hits_of(old), old);
    assert_eq!(total(&out), new.len(), "总量必须对齐，否则 gpui 越界读");
    assert_eq!(out.len(), 3, "run 条数不变");
    assert!(out.iter().map(|r| r.len).sum::<usize>() > 0);
}

/// 两个短码分处不同 run，各自独立换算。
#[test]
fn two_shortcodes_in_different_runs() {
    let old = "a :smile: b :fire: c";
    let new = crate::emoji::replace(old).unwrap();
    let hits = hits_of(old);
    assert_eq!(hits.len(), 2);
    let out = rescale_runs(vec![run(10), run(10)], &hits, old);
    assert_eq!(total(&out), new.len());
}

/// 没有短码时原样返回。
#[test]
fn no_shortcodes_means_no_copy() {
    let out = rescale_runs(vec![run(5), run(3)], &[], "abcde");
    assert_eq!(total(&out), 8);
}

/// 短码在行首：run0 从 0 开始就要缩。
#[test]
fn a_leading_shortcode() {
    let old = ":smile: tail";
    let new = crate::emoji::replace(old).unwrap();
    // 7 + 5 = 12 字节，与原文等长
    let out = rescale_runs(vec![run(7), run(5)], &hits_of(old), old);
    assert_eq!(out[0].len, 4, "短码段");
    assert_eq!(out[1].len, 5, "` tail` 五个字节原样");
    assert_eq!(total(&out), new.len());
}

/// 短码在行尾。
#[test]
fn a_trailing_shortcode() {
    let old = "head :smile:";
    let new = crate::emoji::replace(old).unwrap();
    let out = rescale_runs(vec![run(5), run(7)], &hits_of(old), old);
    assert_eq!(out[0].len, 5);
    assert_eq!(out[1].len, 4);
    assert_eq!(total(&out), new.len());
}
