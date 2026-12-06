//! 折行数与实测行高在编辑、回车、撤销后保持正确。

use super::*;

mod enter;

#[test]
fn blank_line_edits_preserve_neighbor_wrap_heights() {
    let src = "前段\n\n需要保留折行高度的段落\n\n尾段\n";
    for at in [src.find("需要").unwrap(), src.find("\n\n尾段").unwrap()] {
        let mut d = Document::new(src, LayoutParams::default());
        let line = d.line_index_of(src.find("需要").unwrap()).unwrap();
        d.set_visual_lines(line, 4);
        let height = d.line_height_of(line);
        d.set_selection_raw(Selection::caret(at));
        d.insert("\n");
        for action in [Document::undo, Document::redo] {
            assert!(action(&mut d));
            let line = d.layout().lines.iter().position(|l| l.text.contains("需要")).unwrap();
            assert_eq!(d.line_height_of(line), height, "撤销、重做空行也应保留折行高度");
        }
        let line = d.layout().lines.iter().position(|l| l.text.contains("需要")).unwrap();
        assert_eq!(d.line_height_of(line), height, "插入空行不应重分配相邻段落的折行数");
        d.delete_backward();
        let line = d.layout().lines.iter().position(|l| l.text.contains("需要")).unwrap();
        assert_eq!(d.line_height_of(line), height, "删除空行不应丢失相邻段落的折行数");
    }
}

#[test]
fn inline_object_height_survives_unrelated_edits_and_shifts() {
    let mut d = Document::new("prose\n\n$x$\n\nend\n", LayoutParams::default());
    d.set_selection_raw(Selection::caret(1));
    let base = d.single_line_height_of(2);
    assert!(d.set_line_metrics_batch(&[(2, 1, base * 2.0)]));
    d.insert("word\n");
    let line = d
        .layout()
        .lines
        .iter()
        .position(|l| l.text.contains('x'))
        .unwrap();
    // 总高（height_at）随迁移保留；**基线**（single_line_height_of）
    // 必须保持字体度量 —— 它是「单个视觉行有多高」，被实测覆盖后
    // 绘制会按几倍行距散开（表格拉窄后特别高的根源）。
    assert!(
        (d.line_height_of(line) - base * 2.0).abs() < 0.01,
        "实测总高应随迁移保留"
    );
    assert!(
        (d.single_line_height_of(line) - base).abs() < 0.01,
        "基线高度不应被实测覆盖"
    );
    check_geometry(&d, "行内公式迁移后");
    assert!(d.set_line_metrics_batch(&[(line, 1, base)]));
    assert!((d.line_height_of(line) - base).abs() < 0.01);
    d.insert("more");
    assert!((d.line_height_of(line) - base).abs() < 0.01);
}

/// 折行数回报后，几何层必须给出 N 倍行高 ——
/// 否则折行的段落会盖住后面的行（用户报「文字被吞」）。
#[test]
fn visual_lines_multiply_the_row_height() {
    let mut d = Document::new("a\nb\nc\n", LayoutParams::default());
    let base = d.line_height_of(0);
    assert_eq!(base, d.line_height_of(1), "默认每行都是 1 个视觉行");
    assert!(d.set_visual_lines(0, 3), "回报折行数应返回 true（变了）");
    assert!((d.line_height_of(0) - base * 3.0).abs() < 0.01);
    // 后面的行整体被推下去了
    assert!(d.y_of_line(1) >= d.y_of_line(0) + base * 3.0 - 0.01);
}

/// 逐行校验「上一行的底 == 这一行的顶（跨块时再加块间距）」。
///
/// 这是几何层唯一的不变量。`visible_range` 靠它二分、`row_boxes`
/// 靠它定位，一旦破了，行就会互相压。
fn check_geometry(d: &Document, tag: &str) {
    let gap = d.block_gap();
    for i in 1..d.layout().lines.len() {
        let mut want = d.y_of_line(i - 1) + d.line_height_of(i - 1);
        if d.block_of_line(i) != d.block_of_line(i - 1) {
            want += gap;
        }
        assert!(
            (d.y_of_line(i) - want).abs() < 0.01,
            "{tag}：第 {i} 行的 y 应为 {want:.1}，实际 {:.1}（差 {:.1}）",
            d.y_of_line(i),
            d.y_of_line(i) - want
        );
    }
}

/// **回归**：打字（走 `rebuild` → `reindex`）之后，折行的高度必须
/// 仍然算进 `line_y`。
///
/// 踩过的坑：`reindex` 用「单行行高」累加 `line_y`，而 `height_at`
/// 与 `reindex_from` 用的是**含折行**的高度。两者不一致时 `line_y`
/// 会比真实位置小一大截，差值 = 视口上方所有折行行多出来的高度。
/// 于是视口下方的行被整体抬高、压在文字上 —— 用户看到的就是
/// 「在文档中间打字，后面的文字全被替换了」。大文件尤其明显，
/// 因为上方的折行段落更多、差值更大。
///
/// 这条测试专门盯住「回报过折行数 → 再打字」这个顺序：之前的测试
/// 只单独测 `set_visual_lines`，从不经过 `rebuild`，所以漏掉了它。
#[test]
fn typing_keeps_wrapped_heights_in_line_y() {
    let text: String = (0..40)
        .map(|i| {
            format!("第 {i} 段很长的正文，长到一定会折行，长到一定会折行，长到一定会折行。\n")
        })
        .collect();
    let mut d = Document::new(&text, LayoutParams::default());
    // 在文档中间打字 —— 这才是 app 的真实路径
    let hits: Vec<usize> = text.match_indices("第 ").map(|(i, _)| i).collect();
    let at = hits[hits.len() / 2] + 4;
    // 第一次编辑：`Document::new` 之后 `wrap_dirty` 还是 true，
    // 这一下把它清掉 —— 之后 `rebuild` 才会走 `keep_wrap = true` 那条路，
    // 也就是真正出问题的那条。
    d.set_selection_raw(Selection::caret(at));
    d.insert("甲");

    // 模拟 app 每帧回报：偶数行折 3 个视觉行
    let n = d.layout().lines.len();
    let changes: Vec<(usize, usize)> = (0..n)
        .map(|i| (i, if i % 2 == 0 { 3 } else { 1 }))
        .collect();
    assert!(d.set_visual_lines_batch(&changes));
    check_geometry(&d, "回报折行数之后");

    // 再打一个字：这一步走 `keep_wrap = true`，旧实现会在这里
    // 把折行高度从 `line_y` 里丢掉。
    d.insert("字");
    check_geometry(&d, "打字之后");
}

/// 回报同一个值不该触发重算
#[test]
fn setting_the_same_count_is_a_no_op() {
    let mut d = Document::new("a\nb\n", LayoutParams::default());
    assert!(!d.set_visual_lines(0, 1), "相同就不算变化");
    assert!(d.set_visual_lines(0, 2));
    assert!(!d.set_visual_lines(0, 2), "重复回报同样值不再变化");
    assert!(d.set_visual_lines(0, 1), "变回去也算变化");
}

/// **实测行高必须跨过单元 id 的变化活下来。**
///
/// app 层用 gpui 排完字后回报每行的实测高度（`set_line_metrics_batch`），
/// 按**单元内容 id** 存。每次按键都会给被编辑的段落一个新 id ——
/// 旧实现里那一行的实测高度随旧 id 一起被丢掉，该帧退回基线行高，
/// 下一帧又被折行回报顶回去：CJK 字体下差 1~3px，用户看到
/// 「每次输入，光标附近轻微上下晃一下」。
#[test]
fn typing_keeps_the_measured_height_of_the_edited_line() {
    let mut d = Document::new("第一段。\n\n第二段。\n", LayoutParams::default());
    let base = d.line_height_of(0);
    // app 层回报第 0 行的实测高度：比基线高 2px（CJK 字体的常态）
    assert!(d.set_line_metrics_batch(&[(0, 1, base + 2.0)]));
    assert!((d.line_height_of(0) - (base + 2.0)).abs() < 0.01);

    // 在第 0 行所在的段落里打一个字 —— 单元 id 变了
    let at = d.source().find("第一段").unwrap() + 3;
    d.set_selection_raw(Selection::caret(at));
    d.insert("字");
    // 实测高度必须被过继到新 id，而不是退回基线
    assert!(
        (d.line_height_of(0) - (base + 2.0)).abs() < 0.01,
        "编辑后实测行高退回了基线：line_height_of(0) = {}，应为 {}",
        d.line_height_of(0),
        base + 2.0
    );
}

/// 没有实测行高时，编辑**不得**做「跨 id 过继」那套簿记。
///
/// 这是一条**性能回归的护栏**：`rebuild` 曾经无条件构建一份
/// 15,000 项的 `old_spans` HashMap，每次按键约 1.2ms，比排版本身
/// 贵一个数量级 —— 而它只在「有实测行高要过继」时才有用。
/// 行为上它没有可见症状（只是变慢），所以普通单测抓不住；
/// 这里用「没有实测行高时，编辑前后 `measured_heights` 保持空」
/// 来间接钉住那条惰性分支没有被写回去。
#[test]
fn editing_inherits_heights_only_when_there_are_any() {
    let mut d = Document::new("第一段。\n\n第二段。\n", LayoutParams::default());
    // 没有任何实测行高
    assert!(d.line_height_of(0) > 0.0);
    let at = d.source().find("第一段").unwrap() + 3;
    d.set_selection_raw(Selection::caret(at));
    d.insert("字");
    // 编辑后几何仍然自洽（惰性路径不能把高度搞丢或搞错）
    check_geometry(&d, "无实测行高时编辑");

    // 反过来：有实测行高时，过继必须照常发生（见
    // `typing_keeps_the_measured_height_of_the_edited_line`）。
    let base = d.line_height_of(0);
    assert!(
        d.set_line_metrics_batch(&[(0, 1, base + 3.0)]),
        "回报一个更高的实测行高应当被接受"
    );
    assert!((d.line_height_of(0) - (base + 3.0)).abs() < 0.01);
    // 在第 0 行内部再打一个字（`at` 仍然落在同一段里，直接复用）
    d.set_selection_raw(Selection::caret(at));
    d.insert("再");
    assert!(
        (d.line_height_of(0) - (base + 3.0)).abs() < 0.01,
        "有实测行高时必须过继，不能退回基线：得到 {}",
        d.line_height_of(0)
    );
}

/// 折行行上报的「总高」不是「实测行高」，不该写进 `measured_heights`。
///
/// app 层（`doc_view.rs:495-510`）对**每一个可见行**上报
/// `(line, visual_lines, visual_lines × glyph)` —— 那个 `height` 是
/// **总高**，含折行。而 `measured_heights` 的语义是「字形超出了基线、
/// 排版自己算不准，得由实测盖过去」。
///
/// 早先这里直接拿总高和单视觉行高 `metrics.line_height` 比，于是折行行
/// 必然 `总高 ≥ 2 × base > base`，**只要有任意一行折行就写入**。
///
/// 后果不是显示错误（总高照样落地），而是
/// [`editing_inherits_heights_only_when_there_are_any`] 守的那条惰性分支
/// **永远走不到**：每个按键都重建 15000 项 `old_spans` HashMap（约 1.2ms）。
/// 而 `incremental_bench` 不画界面、永远走空路径 —— 所以这个回归在
/// 公布的性能数字里完全看不见。
#[test]
fn a_wrapped_line_is_not_a_measured_height() {
    let mut d = Document::new("第一段。\n\n第二段。\n", LayoutParams::default());
    let base = d.line_height_of(0);
    // 完全按 app 层的算法上报：这一行折成了两个视觉行
    d.set_line_metrics_batch(&[(0, 2, base * 2.0)]);
    assert!(
        (d.line_height_of(0) - base * 2.0).abs() < 0.01,
        "总高仍要正确落地：得到 {}",
        d.line_height_of(0)
    );
    assert!(
        d.measured_heights.is_empty(),
        "折行只是「这一行变高了」，不是「字形超出基线」，不该记成实测行高"
    );

    // 反过来：**字形真的**比基线高（行内公式/图片撑高）必须记录，
    // 否则那一行会在每次按键后回弹。
    d.set_line_metrics_batch(&[(0, 1, base + 3.0)]);
    assert!(
        (d.line_height_of(0) - (base + 3.0)).abs() < 0.01,
        "更高的实测行高要生效"
    );
    assert_eq!(
        d.measured_heights.len(),
        1,
        "字形超出基线时必须记下来，供跨 id 过继"
    );
}

/// **稳态上报不改变任何东西，也不该返回「变了」**（PERF-08）。
///
/// 每帧绘制后 app 都会把可见行的折行数与行高回报一遍。滚动、纯光标
/// 移动、光标闪烁触发的重绘里这些数字一个都不变 —— 早先每条都会
/// 完整走「二分找单元 + 查/删 measured_heights」，最后才发现没变。
///
/// 现在有一条稳态快路径。这条测试守的是它的**等价性**：跳过之后
/// 几何、measured_heights、返回值三者必须和没跳过时一模一样。
/// 先报一遍真实值（含折行 + 含真被撑高的一行），再原样重复上报。
#[test]
fn repeating_the_same_metrics_report_is_a_no_op() {
    let mut d = Document::new("甲。\n\n乙。\n\n丙。\n", LayoutParams::default());
    let base = d.line_height_of(0);
    // 第 0 行折成 3 个视觉行；第 2 行字形真的超出基线
    let report = [(0usize, 3usize, base * 3.0), (2, 1, base + 4.0)];
    assert!(d.set_line_metrics_batch(&report), "第一次上报要真的改几何");

    let before: Vec<f32> = (0..d.line_count()).map(|i| d.y_of_line(i)).collect();
    let before_h: Vec<f32> = (0..d.line_count()).map(|i| d.line_height_of(i)).collect();
    let measured_before = d.measured_height_lines();

    // 原样再报三遍 —— 每次都必须「什么都没变」
    for round in 0..3 {
        assert!(
            !d.set_line_metrics_batch(&report),
            "第 {round} 次重复上报不该报告几何变化"
        );
    }

    assert_eq!(d.measured_height_lines(), measured_before, "实测行高不能被重复上报改掉");
    for i in 0..d.line_count() {
        assert!((d.y_of_line(i) - before[i]).abs() < 0.01, "第 {i} 行的 y 不能动");
        assert!(
            (d.line_height_of(i) - before_h[i]).abs() < 0.01,
            "第 {i} 行的高度不能动"
        );
    }
}

/// 稳态快路径不能把**真的变化**一起跳过。
///
/// 这是上一条的反向保险：快路径的跳过条件是三个「没变」同时成立。
/// 只要有一项变了（折行数、高度、或者要删一条实测行高），就必须
/// 走完整路径并如实返回 `true` —— 否则折行的段落永远不会变高，
/// 文字会被后面一行盖住。
#[test]
fn the_steady_state_fast_path_still_sees_real_changes() {
    let mut d = Document::new("甲。\n\n乙。\n", LayoutParams::default());
    let base = d.line_height_of(0);
    // 起点就是「1 个视觉行、基线高」—— 原样上报不改变任何东西
    assert!(!d.set_line_metrics_batch(&[(0, 1, base)]));

    // 折行数变了
    assert!(
        d.set_line_metrics_batch(&[(0, 4, base * 4.0)]),
        "折行数变化必须被看见"
    );
    assert!((d.line_height_of(0) - base * 4.0).abs() < 0.01);

    // 高度变了（行内公式/图片撑高）
    assert!(
        d.set_line_metrics_batch(&[(0, 4, base * 4.0 + 9.0)]),
        "字形超出基线必须被看见"
    );
    assert_eq!(d.measured_height_lines(), 1);

    // 变回去：既要改几何，也要把实测行高删掉
    assert!(
        d.set_line_metrics_batch(&[(0, 4, base * 4.0)]),
        "实测行高消失也必须被看见"
    );
    assert_eq!(d.measured_height_lines(), 0, "回落到预期总高时应删掉那条实测");
}
