//! 独立图片行识别。

use super::standalone_image;

#[test]
fn image_targets_use_commonmark_escaping_and_titles() {
    assert_eq!(
        standalone_image("![alt](<folder/a b.png> \"title\")"),
        Some("folder/a b.png".into())
    );
    assert_eq!(
        standalone_image(r"![*alt*](folder/a\(1\).png)"),
        Some("folder/a(1).png".into())
    );
    assert!(standalone_image("before ![alt](sample.png)").is_none());
    assert!(standalone_image("![a](a.png) ![b](b.png)").is_none());
    assert!(standalone_image("![broken](").is_none());
}
