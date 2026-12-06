//! 高亮渲染的端到端验证：`==文字==` 画出来时 TextRun 必须带高亮底色。
//!
//! 用户报「能识别但没渲染任何东西」—— 之前只有推理没有实测。这条测试
//! 把真实绘制路径跑一遍：真实文档 → 排版 → build_runs → 检查
//! `background_color`。如果它断了，说明高亮在到达 gpui 之前就丢了。

use antheia_layout::{layout_document, LayoutParams};
use antheia_markdown::parse;

use crate::doc_view::{build_runs, PaintCtx};

#[gpui::test]
fn highlight_runs_carry_a_background_into_the_text_runs(cx: &mut gpui::TestAppContext) {
    let src = "前文 ==重点== 后文\n";
    let doc = parse(src);
    let layout = layout_document(src, &doc, &LayoutParams::default(), None, false);
    let plan = layout
        .lines
        .iter()
        .find(|l| l.text.contains("重点"))
        .expect("高亮行应当在排版结果里");

    let _ = cx.update(|cx| {
        let fonts = crate::theme_bridge::Fonts::resolve(cx.text_system(), None);
        let ctx = PaintCtx {
            scroll_trace: false,
            syntax: Default::default(),
            formulas: Default::default(),
            math_epoch: 0,
            active: None,
            theme: antheia_theme::LIGHT.clone(),
            theme_epoch: 1,
            fonts,
            view_mode: crate::editor::ViewMode::Edit,
            indent_guides: false,
        };
        let runs = build_runs(plan, &ctx);
        // 找到「重点」那几个字所在的 run（按 len 累计定位）
        let mut at = 0usize;
        let mut found: Option<&gpui::TextRun> = None;
        for run in &runs {
            let start = plan.text.find("重点").unwrap();
            if at <= start && start < at + run.len {
                found = Some(run);
                break;
            }
            at += run.len;
        }
        let run = found.expect("高亮文字必须落在某个 run 里");
        assert!(
            run.background_color.is_some(),
            "高亮 run 必须带背景色，实际 {:?}",
            runs.iter().map(|r| (r.len, r.background_color.is_some())).collect::<Vec<_>>()
        );
        let bg = run.background_color.unwrap();
        // 与主题令牌一致（不透明实色，而不是旧版 0.28 透明的 accent）
        assert!(
            (bg.a - 1.0).abs() < 0.001,
            "高亮底色应为不透明实色，实际 alpha {:.2}",
            bg.a
        );
    });
}
