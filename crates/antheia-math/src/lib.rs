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
