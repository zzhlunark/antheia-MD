//! Pure Rust LaTeX layout with embedded glyph outlines; no browser or system font dependency.

pub fn render_svg(latex: &str, font_size: f64, color: [u8; 3]) -> Result<String, String> {
    render(latex, font_size, color, false).map(|r| r.svg)
}

pub struct FormulaSvg {
    pub svg: String,
    pub baseline_ratio: f64,
}

pub fn render_inline_svg(
    latex: &str,
    font_size: f64,
    color: [u8; 3],
) -> Result<FormulaSvg, String> {
    render(latex, font_size, color, true)
}

fn render(latex: &str, font_size: f64, color: [u8; 3], inline: bool) -> Result<FormulaSvg, String> {
    if latex.len() > 16 * 1024 {
        return Err("Formula exceeds 16 KiB".into());
    }
    if !font_size.is_finite() || font_size <= 0.0 {
        return Err("Invalid font size".into());
    }
    let ast = ratex_parser::parse(latex).map_err(|e| e.to_string())?;
    let options = ratex_layout::LayoutOptions::default()
        .with_style(if inline {
            ratex_types::MathStyle::Text
        } else {
            ratex_types::MathStyle::Display
        })
        .with_color(ratex_types::Color::rgb(
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
        ));
    let layout = ratex_layout::layout(&ast, &options);
    let display = ratex_layout::to_display_list(&layout);
    if !display.width.is_finite()
        || !display.total_height().is_finite()
        || display.width > 1000.0
        || display.total_height() > 1000.0
    {
        return Err("Formula is too large".into());
    }
    let padding = if inline { 1.0 } else { 6.0 };
    let svg = ratex_svg::render_to_svg_with_color_syntax(
        &display,
        &ratex_svg::SvgOptions {
            font_size,
            padding,
            stroke_width: 1.0,
            embed_glyphs: true,
            font_dir: String::new(),
        },
        ratex_svg::SvgColorSyntax::Rgb,
    );
    Ok(FormulaSvg {
        svg,
        baseline_ratio: (display.height * font_size + padding)
            / (display.total_height() * font_size + 2.0 * padding),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fractions_roots_and_scripts_produce_standalone_glyphs() {
        let svg = render_svg(
            r"\frac{x^2}{\sqrt{y}} + \sum_{i=1}^{n} i",
            20.0,
            [30, 40, 50],
        )
        .unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("<path") && !svg.contains("<text"));
        assert!(!svg.contains("NaN"));
    }
}

#[cfg(test)]
mod common_syntax_tests {
    /// F-09：常用公式语法覆盖（按使用频率排的 22 类）。
    ///
    /// 每类要求：渲染成功、产出 SVG、且**不产 NaN 尺寸** —— 那是
    /// 「渲染成功但画不出来」的静默失败。这条测试是回归网：升级 ratex
    /// 之后先跑它，常用语法坏了立刻知道，不用等用户报。
    #[test]
    fn common_latex_constructs_render() {
        let cases: [(&str, &str); 22] = [
            ("分式", r"\frac{a}{b}"),
            ("求和带上下限", r"\sum_{i=1}^{n} x_i"),
            ("积分", r"\int_{0}^{1} f(x)\,dx"),
            ("根号", r"\sqrt{2} + \sqrt[3]{x}"),
            ("上下标组合", r"x^2_i"),
            ("希腊字母", r"\alpha \beta \gamma \pi \Omega"),
            ("极限", r"\lim_{x \to \infty} f(x)"),
            ("自适应括号", r"\left( \frac{a}{b} \right)"),
            ("矩阵", r"\begin{matrix} a & b \ c & d \end{matrix}"),
            ("圆括号矩阵", r"\begin{pmatrix} 1 & 2 \ 3 & 4 \end{pmatrix}"),
            ("对齐环境", r"\begin{aligned} x &= 1 \ y &= 2 \end{aligned}"),
            ("分段函数", r"\begin{cases} x & x>0 \ 0 & x\le 0 \end{cases}"),
            ("文本混排", r"\text{当 } x > 0 \text{ 时}"),
            ("集合符号", r"\in \subset \cup \cap \emptyset"),
            ("箭头", r"\rightarrow \Rightarrow \Leftrightarrow"),
            ("关系符", r"\le \ge \ne \approx \equiv"),
            ("微分偏导", r"\partial \nabla \mathrm{d}x"),
            ("上下堆叠", r"\overset{a}{b} \underset{a}{b}"),
            ("省略号", r"\ldots \cdots \vdots \ddots"),
            ("花体黑板", r"\mathcal{F} \mathbb{R}"),
            ("取模", r"a \bmod b \pmod{n}"),
            ("转义花括号", r"\{1, 2, 3\}"),
        ];
        let mut failed: Vec<String> = Vec::new();
        for (label, latex) in cases {
            match super::render_svg(latex, 16.0, [0, 0, 0]) {
                Ok(svg) => {
                    assert!(svg.contains("<svg"), "[{label}] 没产出 SVG");
                    assert!(!svg.contains("NaN"), "[{label}] 尺寸出现 NaN");
                }
                Err(e) => failed.push(format!("{label}: {e}")),
            }
        }
        assert!(
            failed.is_empty(),
            "常用语法渲染失败：\n{}",
            failed.join("\n")
        );
    }
}
