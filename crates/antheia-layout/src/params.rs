//! 排版参数 `LayoutParams` 与按块类型取字号行高。

use super::*;

/// 排版参数。由 app 层从 `antheia_theme::Theme` 算好传进来，
/// 这样本 crate 不需要知道任何颜色。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutParams {
    pub content_width: f32,
    pub body_size: f32,
    pub line_height: f32,
    pub ascent_ratio: f32,
    pub descent_ratio: f32,
    pub heading_scale: [f32; 6],
    pub code_scale: f32,
    pub inline_code_scale: f32,
    pub list_indent: f32,
    pub quote_indent: f32,
    pub radius: f32,
}

impl Default for LayoutParams {
    fn default() -> Self {
        Self {
            content_width: 720.0,
            body_size: 16.0,
            line_height: 1.75,
            ascent_ratio: 0.8,
            descent_ratio: 0.2,
            heading_scale: [1.9, 1.5, 1.25, 1.1, 1.0, 0.92],
            code_scale: 0.875,
            inline_code_scale: 0.9,
            list_indent: 22.0,
            quote_indent: 22.0,
            radius: 8.0,
        }
    }
}

impl LayoutParams {
    pub(crate) fn metrics_for(&self, kind: &BlockKind) -> LineMetrics {
        let (size, lh) = match kind {
            BlockKind::Heading { level } => {
                let i = ((*level).clamp(1, 6) - 1) as usize;
                // 标题行高必须收紧：1.9em 的字配 1.75 行高会散成一团
                (
                    self.body_size * self.heading_scale[i],
                    (self.line_height * 0.82).max(1.15),
                )
            }
            BlockKind::CodeBlock { .. } | BlockKind::Mermaid | BlockKind::MathBlock => {
                (self.body_size * self.code_scale, self.line_height * 0.9)
            }
            // 表格行留足上下呼吸（格内上下留白由行高给出，几何仍只有 row_boxes 一份）
            BlockKind::Table { .. } => (self.body_size * 0.94, self.line_height),
            _ => (self.body_size, self.line_height),
        };
        LineMetrics::new(size, lh, self.ascent_ratio, self.descent_ratio)
    }
}

// ═══════════════════════════════════════════════════════════════
//  增量排版 —— 复用单位与身份
//
//  全量排版的瓶颈是 `plan_lines`（20000 行约 7ms），代价几乎全在
//  「把每一行重新算一遍」。省时间的唯一办法是**少排版行**，不是少分配
//  —— 所以复用单位必须能整体**搬走**，而不是克隆一份。
//
//  复用单位叫「排版单元」（[`UnitSpan`]）：文档里连续的一段物理行，
//  归属同一个顶层块。判断「能不能原样搬走」靠内容寻址的 [`BlockId`]：
//  内容没变 → 同一个 id → 排版结果一字不差。
// ═══════════════════════════════════════════════════════════════
