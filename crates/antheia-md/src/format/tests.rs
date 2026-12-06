//! `format` 的测试：添加与移除标记、选区两端的空格、没有选区时的三种情形。

use super::*;

/// 对 `text` 中 `[` 与 `]` 之间的选区（只有 `|` 时为光标）切换 `mark`，返回同样标注的结果。
fn run(text: &str, mark: &str) -> String {
    let (line, selection) = match text.find('|') {
        Some(at) => (text.replace('|', ""), at..at),
        None => {
            let (a, b) = (text.find('[').unwrap(), text.find(']').unwrap() - 1);
            (text.replace(['[', ']'], ""), a..b)
        }
    };
    let t = toggle(&line, selection, mark);
    let mut out = format!(
        "{}{}{}",
        &line[..t.range.start],
        t.text,
        &line[t.range.end..]
    );
    if t.select.is_empty() {
        out.insert(t.select.start, '|');
    } else {
        out.insert(t.select.end, ']');
        out.insert(t.select.start, '[');
    }
    out
}

#[test]
fn selections_gain_and_lose_marks() {
    assert_eq!(run("甲[乙]丙", "**"), "甲**[乙]**丙");
    assert_eq!(run("甲**[乙]**丙", "**"), "甲[乙]丙");
    assert_eq!(run("甲[**乙**]丙", "**"), "甲[乙]丙");
    assert_eq!(run("a [code] b", "`"), "a `[code]` b");
    assert_eq!(run("a `[code]` b", "`"), "a [code] b");
    assert_eq!(run("[旧]", "~~"), "~~[旧]~~");
    // 选区两端的空格留在标记之外：`** 乙 **` 不构成粗体。
    assert_eq!(run("甲[ 乙 ]丙", "**"), "甲 **[乙]** 丙");
}

#[test]
fn italic_and_bold_marks_are_told_apart() {
    // 粗体中的文字切换斜体：再加一层 `*`，不拆掉粗体。
    assert_eq!(run("**[乙]**", "*"), "***[乙]***");
    assert_eq!(run("***[乙]***", "*"), "**[乙]**");
    assert_eq!(run("***[乙]***", "**"), "*[乙]*");
    assert_eq!(run("*[乙]*", "**"), "***[乙]***");
}

#[test]
fn a_caret_inserts_leaves_or_removes_a_pair() {
    assert_eq!(run("甲|乙", "**"), "甲**|**乙");
    assert_eq!(run("甲**|**乙", "**"), "甲|乙");
    assert_eq!(run("**粗|**后", "**"), "**粗**|后");
    assert_eq!(run("|", "`"), "`|`");
}

#[test]
fn highlight_marks_toggle() {
    assert_eq!(run("甲[乙]丙", "=="), "甲==[乙]==丙");
    assert_eq!(run("甲==[乙]==丙", "=="), "甲[乙]丙");
    assert_eq!(run("甲[==乙==]丙", "=="), "甲[乙]丙");
    assert_eq!(run("甲|乙", "=="), "甲==|==乙");
    assert_eq!(run("甲==|==乙", "=="), "甲|乙");
}

#[test]
fn active_marks_are_the_ones_toggle_would_remove() {
    let line = "a **b** *c* ***d*** e";
    let at = |s: &str| line.find(s).unwrap()..line.find(s).unwrap() + s.len();
    assert!(active(line, at("b"), "**"));
    assert!(!active(line, at("b"), "*"));
    assert!(active(line, at("c"), "*"));
    assert!(active(line, at("d"), "**") && active(line, at("d"), "*"));
    assert!(active(line, at("**b**"), "**"));
    assert!(!active(line, at("e"), "**"));
}

#[test]
fn bold_toggles_like_a_word_processor() {
    // 部分已粗：整段加上，并进原有的。
    assert_eq!(run("甲**乙**[乙丙]丁", "**"), "甲**乙[乙丙]**丁");
    assert_eq!(run("甲[乙**丙**]丁", "**"), "甲**[乙丙]**丁");
    // 全是粗体：去掉；只选中间一部分时把一对标记拆开。
    assert_eq!(run("甲**乙[丙]丁**戊", "**"), "甲**乙**[丙]**丁**戊");
    assert_eq!(run("**[甲乙]**", "**"), "[甲乙]");
    // 已有的 HTML 标签当作粗体，去掉时一并去掉。
    assert_eq!(run("甲<strong>[乙]</strong>丙", "**"), "甲[乙]丙");
    assert_eq!(run("甲<b>乙[丙]</b>", "**"), "甲**乙**[丙]");
    // 紧挨中文标点也只用 **。
    assert_eq!(run("他说[“好”]。", "**"), "他说**[“好”]**。");
    // 光标在粗体中间：去掉这一段。
    assert_eq!(run("**甲|乙**", "**"), "甲|乙");
}

#[test]
fn toggling_twice_restores_the_line() {
    for (line, sel) in [("他说“你好”。", 6..18), ("a **b** c d", 0..11), ("一二三四五", 3..9), ("- 列表**项**目", 2..18), ("> 引用~~删~~", 2..15)] {
        for mark in ["**", "*", "~~"] {
            // 选区里本来一半有一半没有的，按两次会变成全没有，不在这里比。
            if line.contains(mark) {
                continue;
            }
            let t = toggle(line, sel.clone(), mark);
            let mut once = line.to_owned();
            once.replace_range(t.range.clone(), &t.text);
            assert!(!once.contains('<'), "{once}");
            let u = toggle(&once, t.select.clone(), mark);
            let mut twice = once.clone();
            twice.replace_range(u.range.clone(), &u.text);
            let plain = |s: &str| styled_plain(s);
            assert_eq!(plain(&twice), plain(line), "{line:?} {mark} → {once:?} → {twice:?}");
        }
    }
}

/// 去掉 `mark` 之后看得见的字（不比较标记本身，只要切换两次后看起来一样）。
fn styled_plain(s: &str) -> String {
    let md = crate::parse(s);
    format!("{:?}", md.blocks)
}
