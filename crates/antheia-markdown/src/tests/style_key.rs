//! 行内样式键：每个字段都参与、并集可区分。

use super::*;

/// **每个字段都必须进 key。**
///
/// 这是被坑过之后加的回归：`highlight` 加进来时 `key()` 忘了登记，
/// 于是「高亮」与「正文」拿到同一个 key，run 合并缓存把两段揉成一段，
/// 画出来的颜色全错，而且不崩、不报错 —— 极难复现的那一类。
///
/// 这里穷举每一种单字段样式，断言它的 key 与 NONE 不同、且彼此不同。
/// 加新字段时忘了改 `key()`，这个测试会立刻失败。
#[test]
fn every_field_participates_in_the_key() {
    let fields: Vec<(&str, InlineStyle)> = vec![
        ("bold", InlineStyle::bold()),
        ("italic", InlineStyle::italic()),
        ("code", InlineStyle::code()),
        ("strike", InlineStyle::strike()),
        ("math", InlineStyle::math()),
        ("sup", InlineStyle::sup()),
        ("sub", InlineStyle::sub()),
        ("highlight", InlineStyle::highlight()),
        ("footnote", InlineStyle::footnote()),
    ];
    let none = InlineStyle::NONE.key();
    let mut seen: Vec<u16> = vec![none];
    for (name, st) in fields {
        let k = st.key();
        assert_ne!(k, none, "{name} 的 key 必须与 NONE 不同（说明它没被登记进 key）");
        assert!(
            !seen.contains(&k),
            "{name} 的 key {k} 与前面的样式撞了 —— 会被合并缓存揉成同一段"
        );
        seen.push(k);
    }
}

/// `union` 之后 key 要能反映「这是并集」。
/// 并集的 key 不一定等于两个 key 的按位或之外的什么，但至少要
/// 与其中任何一个不同，否则组合样式会被误当成单个样式合并。
#[test]
fn a_union_is_distinguishable_from_its_parts() {
    let b = InlineStyle::bold().key();
    let i = InlineStyle::italic().key();
    let bi = InlineStyle::bold().union(InlineStyle::italic()).key();
    assert_ne!(bi, b);
    assert_ne!(bi, i);
}
