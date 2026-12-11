use super::*;
use antheia_typeset::Item;

#[test]
fn clicking_a_diagram_enters_its_source() {
    let doc = "前言\n\n```mermaid\ngraph TD\nA-->B\n```\n\n后文";
    let e = open(doc, 0);
    let laid = e.laid().unwrap();
    let (block, top) = (1, laid.tops[1]);
    let spot = laid.blocks[block].1.items.iter().find_map(|i| match i {
        Item::Spot { rect, .. } => Some(*rect),
        _ => None,
    });
    let rect = spot.expect("图上有可点范围");
    let hit = laid.hit(rect.x + rect.w / 2.0, top + rect.y + rect.h / 2.0).unwrap();
    let at = hit.source.unwrap();
    assert!(at >= doc.find("graph").unwrap() && at < doc.find("```\n\n后").unwrap(), "落在源码里：{at}");
}

#[test]
fn math_preview_is_framed_while_editing() {
    let doc = "$$\nx^2\n$$\n";
    let e = open(doc, 3);
    let laid = e.laid().unwrap();
    let block = &laid.blocks[0].1;
    assert!(block.preview.is_some(), "光标在公式里时下方有预览");
    assert!(block.items.iter().any(|i| matches!(i, Item::Path { .. })), "预览带框");
}

/// 排好的代码块与 mermaid 图带着复制用的文字。
fn copy_texts(e: &Engine) -> Vec<String> {
    let laid = e.laid().unwrap();
    laid.blocks.iter().flat_map(|(_, b)| b.items.iter()).filter_map(|i| match i {
        Item::Code { text, .. } => Some(text.to_string()),
        _ => None,
    }).collect()
}

#[test]
fn copied_code_has_no_fences_or_language() {
    let doc = "前言\n\n```rust\nfn a() {}\nlet b = 1;\n```\n\n~~~\nplain\n~~~\n\n```mermaid\ngraph TD\nA-->B\n```\n";
    let e = open(doc, 0);
    assert_eq!(copy_texts(&e), ["fn a() {}\nlet b = 1;", "plain", "graph TD\nA-->B"]);
}

#[test]
fn no_copy_button_while_code_shows_its_source() {
    let doc = "```rust\nfn a() {}\n```\n";
    let e = open(doc, doc.find("fn").unwrap());
    assert!(copy_texts(&e).is_empty(), "光标在代码块里时不出复制按钮");
}
