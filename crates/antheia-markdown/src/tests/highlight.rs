//! `==高亮==` 标注：不丢字节、与粗体组合、代码内不生效。

use super::*;

/// `==x==` 里的内容要带高亮标。
#[test]
fn marks_highlighted_text() {
    let src = "a ==重点== b";
    let doc = parse(src);
    let spans: Vec<_> = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .cloned()
        .collect();
    let hl: Vec<_> = spans.iter().filter(|s| s.style.highlight).collect();
    assert_eq!(hl.len(), 1, "应当恰好一段被标成高亮：{:?}", spans.iter().map(|s| (&s.src, s.style.highlight)).collect::<Vec<_>>());
    assert_eq!(&src[hl[0].src.clone()], "重点", "高亮区间应当是里的内容");
}

/// 闭合不成对时**不能吞字**：`==x` 得原样留着。
#[test]
fn unclosed_marker_is_left_alone() {
    let src = "a ==没闭合";
    let doc = parse(src);
    let text: String = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .map(|s| src[s.src.clone()].to_string())
        .collect();
    assert_eq!(text, "a ==没闭合", "未闭合的 == 必须原样保留");
}

/// 行内代码里的 `==` 不算高亮。
#[test]
fn code_spans_do_not_highlight() {
    let src = "`a == b` 外面 ==高亮==";
    let doc = parse(src);
    let code = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .find(|s| s.style.code)
        .expect("应当有一段行内代码");
    assert!(
        !code.style.highlight,
        "行内代码里的 == 是相等判断，不能当高亮"
    );
    let hl = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .any(|s| s.style.highlight);
    assert!(hl, "代码外的高亮要正常识别");
}

/// **不能丢正文字节。** 这是解析层的第一底线。
///
/// 注意断言是「剔除 == 定界符之后」仍等于原文 —— 定界符本来就该
/// 在显示时消失（这是高亮的语义），但它不能把**内容**也带走。
#[test]
fn highlight_never_loses_a_byte() {
    for (src, want) in [
        ("==x==", "x"),
        ("a ==重点== b", "a 重点 b"),
        ("==A== 中间 ==B== 多个", "A 中间 B 多个"),
        ("只有 ==没闭合", "只有 ==没闭合"),
        ("==", "=="),
        ("===", "==="),
        ("===x===", "===x==="),
        ("a === b", "a === b"),
    ] {
        let doc = parse(src);
        let text: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .map(|s| src[s.src.clone()].to_string())
            .collect();
        let joined = text.join("");
        assert_eq!(
            joined, want,
            "「{src}」剥离定界符后应当是「{want}」，实际拼出「{joined}」"
        );
    }
}

/// 高亮不能吞掉**嵌套在内的其他格式**。
///
/// `**==粗高亮==**` 的片段要既有粗体又有高亮 —— 合并而不是覆盖。
#[test]
fn highlight_composes_with_bold() {
    let src = "**==粗高亮==**";
    let doc = parse(src);
    let both: Vec<_> = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .filter(|s| s.style.highlight && s.style.bold)
        .collect();
    assert_eq!(
        both.len(),
        1,
        "应当恰好一段同时是粗体+高亮，实际 {:?}",
        doc.blocks
            .iter()
            .flat_map(|b| b.inlines.iter())
            .map(|s| (src[s.src.clone()].to_string(), s.style.bold, s.style.highlight))
            .collect::<Vec<_>>()
    );
    assert_eq!(&src[both[0].src.clone()], "粗高亮");
}

/// 多个 `==` 要两两配对，不能跨对匹配。
#[test]
fn pairs_match_enclosed_pairs() {
    let src = "==A== 和 ==B==";
    let doc = parse(src);
    let hl: Vec<_> = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .filter(|s| s.style.highlight)
        .map(|s| src[s.src.clone()].to_string())
        .collect();
    assert_eq!(hl, vec!["A".to_string(), "B".to_string()], "应当各自配对");
}

#[test]
fn highlight_can_cross_a_soft_break() {
    let src = "==第一行\n第二行==";
    let doc = parse(src);
    let hl: Vec<_> = doc
        .blocks
        .iter()
        .flat_map(|b| b.inlines.iter())
        .filter(|s| s.style.highlight)
        .map(|s| src[s.src.clone()].to_string())
        .collect();
    assert_eq!(hl, vec!["第一行".to_string(), "第二行".to_string()]);
}
