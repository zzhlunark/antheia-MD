use super::*;
use antheia_typeset::{ImageSlot, Item};
use std::path::PathBuf;
use std::sync::Arc;

#[test]
fn mermaid_flowchart_draws_shapes() {
    let doc = "intro\n\n```mermaid\ngraph TD\n  A[开始] --> B{判断}\n  B -->|是| C[结束]\n```\n";
    let e = open(doc, 0);
    let laid = e.laid().unwrap();
    let diagram = &laid.blocks[1].1;
    assert!(diagram.items.iter().any(|i| matches!(i, Item::Path { .. })), "流程图应画出描边");
    assert!(diagram.height > 60.0);
}

#[test]
fn image_load_relayouts_only_its_block() {
    let img = if cfg!(windows) { "C:/tmp/a.png" } else { "/tmp/a.png" };
    let doc = format!("a\n\n![x]({img})\n\nb\n");
    let mut e = open(&doc, 0);
    let wanted = e.take_wanted();
    assert_eq!(wanted.len(), 1);
    let before: Vec<_> = e.laid().unwrap().blocks.iter().map(|(_, b)| Arc::clone(b)).collect();
    e.set_image(PathBuf::from(img), ImageSlot::Ready { width: 400, height: 200, density: 1 });
    let mut key = Key::default();
    key.images = 1;
    e.layout(key, &Theme::light(), &mut Fake);
    let after = &e.laid().unwrap().blocks;
    assert!(Arc::ptr_eq(&before[0], &after[0].1) && Arc::ptr_eq(&before[2], &after[2].1));
    assert!(after[1].1.height > before[1].height + 100.0, "图片读好后应撑开");
}
