//! 惰性边界差分：逐字符编辑的增量解析与全量解析一致。

use super::*;

#[test]
fn differential_is_not_vacuous() {
    // 必须先证明差分有在跑：增量路径全都返回 None 的话，
    // 后面那条「全绿」什么都不能说明。
    let took = INERT_BASES
        .iter()
        .filter(|(base, anchor, n, _)| {
            let offset = base.find(anchor).unwrap() + at(anchor, *n);
            let mut new = String::with_capacity(base.len() + 3);
            new.push_str(&base[..offset]);
            new.push('字');
            new.push_str(&base[offset..]);
            let edit = Edit {
                start: offset,
                old_end: offset,
                new_end: offset + 3,
            };
            parse_incremental(&new, parse(base), &edit, &edit.prev_from(base)).is_some()
        })
        .count();
    assert!(
        took >= INERT_BASES.len() / 2,
        "差分空转：只有 {took}/{} 个上下文走到了增量",
        INERT_BASES.len()
    );
}

/// **核心差分**：每个候选字符、每种上下文，增量结果必须与全量一致。
///
/// 这是「删掉字符白名单、只留结构自检」这条决策的全部依据。
/// 谁想改回去或往任何方向调整，先跑这条；红了就是真的会排错。
#[test]
fn every_candidate_character_matches_full_parse() {
    let mut bad = Vec::new();
    for ch in INERT_CANDIDATES {
        for (base, anchor, n, label) in INERT_BASES {
            let offset = base.find(anchor).unwrap() + at(anchor, *n);
            let mut new = String::with_capacity(base.len() + ch.len());
            new.push_str(&base[..offset]);
            new.push_str(ch);
            new.push_str(&base[offset..]);
            let edit = Edit {
                start: offset,
                old_end: offset,
                new_end: offset + ch.len(),
            };
            let prev = parse(base);
            if let Some((inc, _)) = parse_incremental(&new, prev, &edit, &edit.prev_from(base))
                && !same_doc(&inc, &parse(&new))
            {
                bad.push(format!("`{ch}` @ {label}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "这些字符会让增量结果与全量不一致，必须退回全量：\n{}",
        bad.join("\n")
    );
}

/// 生产路径**必须**真的走增量：中文标点不该被字符判据挡住。
///
/// 这条是「5.5ms → 0.19ms」的守门人。字符白名单复活它会立刻红。
#[test]
fn chinese_punctuation_takes_the_incremental_path() {
    let base = "普通的一段正文。\n\n后文。\n";
    let anchor = "普通的一段正文";
    let offset = base.find(anchor).unwrap() + anchor.len(); // `。` 之前
    for ch in ["！", "？", "；", "：", "“", "（", "—", "…"] {
        let mut new = String::with_capacity(base.len() + ch.len());
        new.push_str(&base[..offset]);
        new.push_str(ch);
        new.push_str(&base[offset..]);
        let edit = Edit {
            start: offset,
            old_end: offset,
            new_end: offset + ch.len(),
        };
        let prev = parse(base);
        assert!(
            parse_incremental(&new, prev, &edit, &edit.prev_from(base)).is_some(),
            "`{ch}` 该走增量重解析（否则每敲一次这个标点都全量重排）"
        );
    }
}

/// 反过来：真的会破坏自足性的编辑，必须**仍然**退回全量。
///
/// 没有这条，把所有判据都删掉也能让上面几条全绿。
#[test]
fn genuinely_dangerous_edits_still_fall_back() {
    // 增删换行 —— 判据 1
    let base = "一段。\n\n二段。\n";
    let anchor = "一段。";
    let off = base.find(anchor).unwrap() + anchor.len();
    let new = format!("{}\n{}", &base[..off], &base[off..]);
    let edit = Edit {
        start: off,
        old_end: off,
        new_end: off + 1,
    };
    assert!(
        parse_incremental(&new, parse(base), &edit, &edit.prev_from(base)).is_none(),
        "增删换行必须退回全量"
    );

    // 未闭合围栏 —— 判据 3
    let base = "```\n代码\n";
    let anchor = "``";
    let off = base.find(anchor).unwrap() + anchor.len();
    let mut new = String::with_capacity(base.len() + 3);
    new.push_str(&base[..off]);
    new.push_str("字");
    new.push_str(&base[off..]);
    let edit = Edit {
        start: off,
        old_end: off,
        new_end: off + 3,
    };
    assert!(
        parse_incremental(&new, parse(base), &edit, &edit.prev_from(base)).is_none(),
        "未闭合围栏必须退回全量"
    );

    // 贴上块边界 —— 判据 5
    let base = "一段。\n\n二段。\n";
    let anchor = "一段。";
    let off = base.find(anchor).unwrap() + anchor.len();
    let edit = Edit {
        start: off,
        old_end: off,
        new_end: off + 1,
    };
    assert!(
        parse_incremental("#", parse(base), &edit, &edit.prev_from(base)).is_none(),
        "贴边的编辑必须退回全量"
    );
}
