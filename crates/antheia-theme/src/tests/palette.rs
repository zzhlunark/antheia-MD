//! 调色板目标值、语义 token、提示块配色与主题插值。

use super::*;

/// 配色回归钉子（Apple HIG 深色模式 + 浅色 AA 补测）。
///
/// 早先只测暗色，理由是「浅色是用户认可的基线」—— 但 text_faint
/// 0x9398A0 对页面只有 2.82:1 的事实说明：基线也会藏着看不清的
/// 小字。现在两套主题都跑同一组断言（文案里的 dark 前缀保留，
/// 标记这条测试的历史出身）。
#[test]
fn dark_palette_hits_apple_hig_targets() {
    for t in [&DARK, &LIGHT] {
        let light = t.appearance == Appearance::Light;
        let tag = if light { "light" } else { "dark" };
        let _ = tag;
        palette_assertions(t);
    }
}

fn palette_assertions(t: &Theme) {
    let _ = &t.name;

    // 1. 正文背景不能是纯黑。纯黑配白字 21:1，长时间阅读刺眼 ——
    //    Apple 深色也不是 #000（systemBackground 与
    //    secondarySystemBackground 之间存在语义区分）。这里按
    //    "正文对背景 < 15:1" 约束：够清楚，但不扎眼。
    let body = t.text.contrast(t.bg);
    assert!((4.5..15.0).contains(&body), "dark: body text {:.2}:1 不在 4.5~15 之间", body);

    // 2. text_faint 不是装饰色：它画行号、代码块语言标签、HTML 标记、
    //    侧栏未选中 tab —— 全是小字正文。三处底色都要过 AA。
    for (where_, back) in [
        ("bg", t.bg),
        ("surface", t.surface),
        ("code_bg", t.code_bg),
    ] {
        let r = t.text_faint.contrast(back);
        assert!(r >= 4.5, "dark: text_faint on {} 只有 {:.2}:1", where_, r);
    }

    // 3. 层级必须单调：heading > text > muted > faint。
    //    乱序 = 用户分不清谁是标题、谁是正文、谁是注释。
    //    「强」的方向随外观反转：深色里更亮 = 更强，浅色里更暗 = 更强。
    let lum = |c: Rgb| c.luminance();
    let (stronger, _weaker) = if t.bg.is_dark() {
        (true, false)
    } else {
        (false, true)
    };
    let cmp = |a: Rgb, b: Rgb, what: &str| {
        let (la, lb) = (lum(a), lum(b));
        let ok = if stronger { la > lb } else { la < lb };
        assert!(ok, "{}: {} 的强弱层级乱了（lum {:.3} vs {:.3}）", t.name, what, la, lb);
    };
    cmp(t.heading, t.text, "heading 对 text");
    cmp(t.text, t.text_muted, "text 对 muted");
    cmp(t.text_muted, t.text_faint, "muted 对 faint");

    // 4. 表面分层：surface 与 bg 必须可区分（方向随外观）。
    {
        let (ls, lb_) = (lum(t.surface), lum(t.bg));
        let ok = if stronger { ls > lb_ } else { ls < lb_ };
        assert!(ok, "{}: surface 与 bg 不该同亮（lum {:.3} vs {:.3}）", t.name, ls, lb_);
    }

    // 4b. 窗口描边：比 bg 和 surface 都更“外”一档（浅色更暗、深色更亮），但只是一根细线。
    for back in [t.bg, t.surface] {
        let (le, lb_) = (lum(t.window_edge), lum(back));
        let ok = if stronger { le > lb_ } else { le < lb_ };
        assert!(ok, "{}: window_edge 方向不对（lum {:.3} vs {:.3}）", t.name, le, lb_);
        let r = t.window_edge.contrast(back);
        assert!((1.1..2.0).contains(&r), "{}: window_edge 对底色 {:.2}:1，太淡或太重", t.name, r);
    }

    // 4c. 键帽：标签字在面上过 AA，描边看得见，键沿比面「低」一档。
    for (fg, what) in [(t.text_muted, "text_muted"), (t.accent, "accent")] {
        let r = fg.contrast(t.keycap_bg);
        assert!(r >= 4.5, "{}: {what} 在键帽上只有 {:.2}:1", t.name, r);
    }
    for back in [t.bg, t.keycap_bg] {
        let r = t.keycap_border.contrast(back);
        assert!(r >= 1.25, "{}: 键帽描边对底色 {:.2}:1，看不见", t.name, r);
    }
    assert!(lum(t.keycap_lip) < lum(t.keycap_bg), "{}: 键沿应比键帽面暗", t.name);
    assert!(t.keycap_lip.contrast(t.keycap_bg) >= 1.08, "{}: 键沿与键帽面分不开", t.name);

    // 5. 正文小字：链接必须过 AA（黑白灰下链接就是比正文亮/暗一档的灰）。
    {
        let r = t.link.contrast(t.bg);
        assert!(r >= 4.5, "{}: link 只有 {:.2}:1", t.name, r);
    }
    // accent_text 是 accent 色块上的文字（主按钮）——对 accent 过
    // AA；两套主题各自成立（暗色亮灰底配近黑、亮色深灰底配白字）。
    {
        let r = t.accent_text.contrast(t.accent);
        assert!(r >= 4.5, "{}: accent_text 对 accent 只有 {:.2}:1", t.name, r);
    }

    // 6. 系统蓝本身对 bg 也要 ≥ 4.5（图标/选中行）。
    let a = t.accent.contrast(t.bg);
    assert!(a >= 4.5, "dark: accent 只有 {:.2}:1", a);

    // 7. 列表符号是一块实心图形，不是文字：按 UI 组件 3:1 判，
    //    但旧值 2.03:1 在深色底上基本看不见，这里要求 4.5。
    let b = t.accent_muted.contrast(t.bg);
    assert!(b >= 4.5, "dark: accent_muted(列表符号) 只有 {:.2}:1", b);

    // 8. 选区/搜索高亮是叠在 bg 上的半透明色，必须合成后再算：
    //    用户是隔着它读正文的。
    let over_bg = |c: Rgba| -> Rgb {
        let a = c.a as f32 / 255.0;
        let mix = |f: u8, b: u8| (f as f32 * a + b as f32 * (1.0 - a)).round() as u8;
        Rgb::new(
            mix(c.rgb.r, t.bg.r),
            mix(c.rgb.g, t.bg.g),
            mix(c.rgb.b, t.bg.b),
        )
    };
    for (name, sel) in [
        ("selection", t.selection),
        ("selection_inactive", t.selection_inactive),
    ] {
        let on = over_bg(sel);
        let r = t.text.contrast(on);
        assert!(r >= 4.5, "dark: 选中态之上正文 {} 只有 {:.2}:1", name, r);
    }
    // 选区必须是看得见的：合成后与 bg 的差异够不够大。
    let sel = over_bg(t.selection);
    let vis = sel.contrast(t.bg);
    assert!(vis >= 1.2, "dark: selection 与 bg 只差 {:.2}:1，几乎看不见", vis);

    // 9. 滚动条滑块：WCAG 1.4.11 对 UI 组件要 3:1。
    let s = t.scrollbar_thumb.contrast(t.bg);
    assert!(s >= 3.0, "dark: scrollbar_thumb 只有 {:.2}:1", s);

    // 10. 勾选标记是拿背景色画在 task_done 上的，所以两者必须分得开。
    let ck = t.bg.contrast(t.task_done);
    assert!(ck >= 3.0, "dark: 勾选标记与底色只差 {:.2}:1", ck);

    // 11. 代码/行内代码：正文级 AA。
    let cf = t.code_fg.contrast(t.code_bg);
    assert!(cf >= 4.5, "dark: code_fg on code_bg 只有 {:.2}:1", cf);
    let ic = t.inline_code_fg.contrast(t.inline_code_bg);
    assert!(ic >= 4.5, "dark: inline_code_fg on inline_code_bg 只有 {:.2}:1", ic);

    // 12. 光标在任何一层底色上都要看得见（在代码块里更是如此，
    //     曾经有过「代码块内没有光标」的 bug）。
    let caret = t.caret.contrast(t.code_bg);
    assert!(caret >= 3.0, "dark: caret 在 code_bg 上只有 {:.2}:1", caret);
}

/// 新增字段必须在两套主题里都有合理值，且 blend 能正确插值。
#[test]
fn new_semantic_tokens_are_filled_and_blend() {
    // accent_text 是 accent 色块上的文字，两套主题都与 accent 不同：
    // 暗色 = 亮灰底配近黑，亮色 = 深灰底配白字（黑白灰体系）。
    assert_ne!(LIGHT.accent_text, LIGHT.accent, "亮色 accent_text 应为 accent 底上的白字");
    assert_ne!(DARK.accent_text, DARK.accent, "暗色 accent_text 应为 accent 底上的近黑");

    // 滚动条 token 两套都不能等于各自的背景色（否则滑块隐身）。
    for t in [&DARK, &LIGHT] {
        assert_ne!(t.scrollbar_thumb, t.bg, "{}: 滑块与背景同色", t.name);
    }

    // blend 的两端必须精确落在各主题自己的值上。
    let start = DARK.blend(&LIGHT, 0.0);
    assert_eq!(start.accent_text, DARK.accent_text);
    assert_eq!(start.scrollbar_thumb, DARK.scrollbar_thumb);
    let end = DARK.blend(&LIGHT, 1.0);
    assert_eq!(end.accent_text, LIGHT.accent_text);
    assert_eq!(end.scrollbar_thumb, LIGHT.scrollbar_thumb);
}

/// 语义状态色的契约。
///
/// 状态色是小号正文（保存状态那行 11.5px），不是装饰图形，所以
/// 按 AA 4.5 判。而且它们画在标题栏上，还常叠在 hover 提亮层上 ——
/// 所以按最坏底色（surface 再叠一层 hover）来校，比按裸 bg 校更严。
#[test]
fn state_colors_hit_semantic_targets() {
    let over = |c: Rgba, back: Rgb| -> Rgb {
        let a = c.a as f32 / 255.0;
        let mix = |f: u8, b: u8| (f as f32 * a + b as f32 * (1.0 - a)).round() as u8;
        Rgb::new(mix(c.rgb.r, back.r), mix(c.rgb.g, back.g), mix(c.rgb.b, back.b))
    };

    for t in [&DARK, &LIGHT] {
        // 最坏底色：标题栏 surface 上再叠 hover（深色是白 6%，浅色是黑 5%）
        let pill = over(t.hover, t.surface);

        for (name, c) in [
            ("danger", t.danger),
            ("warning", t.warning),
            ("success", t.success),
            ("info", t.info),
        ] {
            for (where_, back) in [("bg", t.bg), ("surface", t.surface), ("pill", pill)] {
                let r = c.contrast(back);
                assert!(
                    r >= 4.5,
                    "{}: {} 在最坏底色 {} 上只有 {:.2}:1（要 ≥ 4.5）",
                    t.name, name, where_, r
                );
            }
        }

        // 状态色必须互相可分：四个挤成一个颜色就失去语义了。
        // 用两两之间的对比度兜底，哪怕都很亮也不能一模一样。
        let states = [t.danger, t.warning, t.success, t.info];
        for i in 0..states.len() {
            for j in (i + 1)..states.len() {
                assert_ne!(states[i], states[j], "{}: 两个状态色完全相同", t.name);
            }
        }
    }
}

/// `danger_bg` 是背景：白字压上去要够，且它自己要和周围分得开。
#[test]
fn danger_background_carries_white_text() {
    let white = Rgb::hex(0xFFFFFF);
    for t in [&DARK, &LIGHT] {
        let r = white.contrast(t.danger_bg);
        assert!(r >= 4.5, "{}: 危险底色上的白字只有 {:.2}:1", t.name, r);
        let sep = t.danger_bg.contrast(t.surface);
        assert!(sep >= 1.25, "{}: 危险底色与 surface 只差 {:.2}:1", t.name, sep);
    }
}

/// Tooltip：文字必须清楚，且浮层要与页面分得开。
///
/// 深色下「与页面的亮度差」故意不要求 ≥ 3 —— tooltip 在深色
/// 界面里本来就是靠投影（`shadow_md`）托起来的，亮度和背景接近是
/// macOS 深色模式的标准做法。所以这里只钉「文字可读」这一条硬要求。
///
/// ## 两套取值不该相同（这条测试改过一次）
///
/// 原来这里断言 `DARK.tooltip_bg == LIGHT.tooltip_bg`，理由是
/// 「浮层与页面层次解耦」。深色下成立；浅色下就是一块近乎黑的方块
/// 压在亮界面上，而且同屏的 toast / 设置面板都是浅色的，风格打架。
///
/// 现在改成断言相反的事：浅色必须是浅底、深色必须是深底。
/// 谁要把两者统一回去，这条会红。
#[test]
fn tooltip_text_is_readable_in_both_appearances() {
    for t in [&DARK, &LIGHT] {
        let r = t.tooltip_fg.contrast(t.tooltip_bg);
        assert!(r >= 4.5, "{}: tooltip 文字只有 {:.2}:1", t.name, r);
    }
    // 浅色底必须亮、深色底必须暗。判据直接看亮度：
    // 浅色浮层亮度 > 0.5，深色 < 0.5。
    assert!(
        LIGHT.tooltip_bg.luminance() > 0.5,
        "浅色 tooltip 必须是浅底，当前亮度 {:.2}",
        LIGHT.tooltip_bg.luminance()
    );
    assert!(
        DARK.tooltip_bg.luminance() < 0.5,
        "深色 tooltip 必须是深底，当前亮度 {:.2}",
        DARK.tooltip_bg.luminance()
    );
    // 浅色下底色与页面分不开（1.03:1），描边是唯一的边界信号，
    // 必须真的能画出来。防的是「有人把描边设成透明或同色」。
    let edge = LIGHT.tooltip_border.contrast(LIGHT.tooltip_bg);
    assert!(
        edge >= 1.5,
        "浅色 tooltip 描边对底色只有 {:.2}:1，浮层会看不出边界",
        edge
    );
    // 深色下靠投影，描边弱没关系，但不能等于底色（等于没画）。
    assert_ne!(
        DARK.tooltip_border, DARK.tooltip_bg,
        "深色 tooltip 描边不能与底色同值"
    );
}

/// Callout 三种颜色各自的契约。
///
/// 这一条是 task-3 的核心：原来 app 层用一个颜色同时做标题色和
/// 底色（底色 = 它 × 10%），于是标题和底色天生挨得近，`fg/bg` 上不了
/// 4.5 —— 那是模型问题，不是选色问题。拆成 bg/bar/fg 之后才可能过。
#[test]
fn callout_colors_are_readable() {
    for t in [&DARK, &LIGHT] {
        let kinds = [
            ("note", t.callout_note),
            ("tip", t.callout_tip),
            ("important", t.callout_important),
            ("warning", t.callout_warning),
            ("caution", t.callout_caution),
            ("custom", t.callout_custom),
        ];
        for (name, c) in kinds {
            // 标题（14px 粗体）压在自己的底色上
            let fg = c.fg.contrast(c.bg);
            assert!(
                fg >= 4.5,
                "{}: callout.{} 标题对底色只有 {:.2}:1（要 ≥ 4.5）",
                t.name, name, fg
            );
            // 竖条/图标对页面底色（WCAG 1.4.11 图形 3:1）
            let bar = c.bar.contrast(t.bg);
            assert!(
                bar >= 3.0,
                "{}: callout.{} 竖条对页面只有 {:.2}:1（要 ≥ 3.0）",
                t.name, name, bar
            );
            // 正文（theme.text）压在提示块底色上 —— 这才是用户读得最多的
            let body = t.text.contrast(c.bg);
            assert!(
                body >= 4.5,
                "{}: callout.{} 正文对底色只有 {:.2}:1",
                t.name, name, body
            );
            // 底色必须和页面分得开，否则提示块等于没画
            let sep = c.bg.contrast(t.bg);
            assert!(
                sep >= 1.05,
                "{}: callout.{} 底色与页面只差 {:.2}:1（看不见）",
                t.name, name, sep
            );
            // 五种提示块必须彼此可分（色相识别是 callout 的全部意义）
            for (other, oc) in kinds {
                if other == name {
                    continue;
                }
                assert_ne!(c.bar, oc.bar, "{}: callout.{} 与 {} 竖条同色", t.name, name, other);
            }
        }
    }
}

/// 新字段都必须在 blend 两端精确落位，且中点真的在中间。
#[test]
fn semantic_tokens_blend() {
    let start = DARK.blend(&LIGHT, 0.0);
    assert_eq!(start.danger, DARK.danger);
    assert_eq!(start.tooltip_bg, DARK.tooltip_bg);
    assert_eq!(start.callout_note.bg, DARK.callout_note.bg);
    assert_eq!(start.callout_caution.fg, DARK.callout_caution.fg);

    let end = DARK.blend(&LIGHT, 1.0);
    assert_eq!(end.danger, LIGHT.danger);
    assert_eq!(end.callout_important.bar, LIGHT.callout_important.bar);

    // 中点既不是起点也不是终点 —— 否则过渡动画等于没做
    let mid = DARK.blend(&LIGHT, 0.5);
    assert_ne!(mid.danger, DARK.danger);
    assert_ne!(mid.danger, LIGHT.danger);
    assert_ne!(mid.callout_tip.bar, DARK.callout_tip.bar);
}

/// blend 的两端必须精确，中点必须真的在中间；枚举在 t≥0.5 切到目标侧。
#[test]
fn blend_endpoints_midpoint_and_enums() {
    let dark = &DARK;
    let light = &LIGHT;

    let start = dark.blend(light, 0.0);
    assert_eq!(start.bg, dark.bg);
    assert_eq!(start.appearance, dark.appearance);

    let end = dark.blend(light, 1.0);
    assert_eq!(end.bg, light.bg);
    assert_eq!(end.name, light.name);

    let mid = dark.blend(light, 0.5);
    assert_ne!(mid.bg, dark.bg);
    assert_ne!(mid.bg, light.bg);
    // 字号相同就保持相同，不被插值搞歪
    assert_eq!(mid.typography.body_size, light.typography.body_size);
    // appearance / 字重在 t≥0.5 切到目标侧
    assert_eq!(mid.appearance, light.appearance);
    assert_eq!(mid.typography.heading_weight, light.typography.heading_weight);
}
