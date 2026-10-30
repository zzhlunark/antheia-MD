use crate::editor::{Editor, ViewMode};
use gpui::{Context, RenderImage, Task};
use lru::LruCache;
use std::{collections::HashMap, num::NonZeroUsize, ops::Range, sync::Arc};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct FormulaKey {
    latex: String,
    font_size: u32,
    color: [u8; 3],
}

pub struct Formula {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    bytes: usize,
}

#[derive(Clone)]
pub struct FormulaSpan {
    pub range: Range<usize>,
    pub formula: Arc<Formula>,
    pub scale: f32,
}

pub type Formulas = Arc<HashMap<FormulaKey, Arc<Formula>>>;

pub struct InlineMathState {
    pub ready: Formulas,
    pub epoch: u64,
    cache: LruCache<FormulaKey, Result<Arc<Formula>, String>>,
    tasks: HashMap<FormulaKey, Task<()>>,
    bytes: usize,
    /// PERF-09：统一口径的统计（命中/未命中/淘汰/驻留）。
    /// 「未命中」= 排进了后台渲染队列；「淘汰」= 字节预算挤出去的。
    pub stats: crate::cache_stats::CacheStats,
}

impl Default for InlineMathState {
    fn default() -> Self {
        Self {
            ready: Arc::default(),
            epoch: 0,
            cache: LruCache::new(NonZeroUsize::new(128).unwrap()),
            tasks: HashMap::new(),
            bytes: 0,
            stats: crate::cache_stats::CacheStats::default(),
        }
    }
}

fn key(latex: &str, font_size: f32, color: [u8; 3]) -> FormulaKey {
    FormulaKey {
        latex: latex.to_string(),
        font_size: font_size.to_bits(),
        color,
    }
}

fn ranges(text: &str, runs: &[antheia_layout::RunSpec]) -> Vec<Range<usize>> {
    let mut at = 0;
    let mut out = Vec::new();
    for run in runs {
        let end = at + run.len;
        if run.style.math && run.len > 0 && run.len <= 4096 && end <= text.len() && out.len() < 32 {
            out.push(at..end);
        }
        at = end;
    }
    out
}

pub fn spans(
    text: &str,
    runs: &[antheia_layout::RunSpec],
    font_size: f32,
    color: [u8; 3],
    width: f32,
    ready: &Formulas,
) -> Vec<FormulaSpan> {
    ranges(text, runs)
        .into_iter()
        .filter_map(|range| {
            let formula = ready
                .get(&key(&text[range.clone()], font_size, color))?
                .clone();
            let scale = ((width - 4.0).max(1.0) / formula.width).min(1.0);
            Some(FormulaSpan {
                range,
                formula,
                scale,
            })
        })
        .collect()
}

impl Editor {
    pub fn request_inline_math(&mut self, lines: &[usize], cx: &mut Context<Self>) {
        if self.view_mode == ViewMode::Source {
            return;
        }
        let color = self.theme.math_fg;
        let color = [color.r, color.g, color.b];
        let active = self.doc.active_block();
        let mut keys = Vec::new();
        for &line in lines {
            let Some(plan) = self.doc.layout().lines.get(line) else {
                continue;
            };
            if active == Some(plan.block_index) {
                continue;
            }
            if plan.table.is_some() {
                for cell in &plan.cells {
                    for range in ranges(&cell.text, &cell.runs) {
                        keys.push(key(
                            &cell.text[range],
                            self.theme.typography.body_size * 0.94,
                            color,
                        ));
                    }
                }
            } else {
                for range in ranges(&plan.text, &plan.runs) {
                    keys.push(key(&plan.text[range], plan.metrics.font_size, color));
                }
            }
        }
        let epoch = self.document_epoch;
        for key in keys {
            if self.inline_math.cache.get(&key).is_some()
                || self.inline_math.tasks.contains_key(&key)
            {
                self.inline_math.stats.hit();
                continue;
            }
            if self.inline_math.tasks.len() >= 2 {
                break;
            }
            self.inline_math.stats.miss();
            let task_key = key.clone();
            let task = cx.spawn(async move |this, cx| {
                let work = task_key.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        std::panic::catch_unwind(|| render(&work))
                            .unwrap_or_else(|_| Err("Formula render failed".into()))
                    })
                    .await;
                this.update(cx, |e, cx| {
                    e.inline_math.tasks.remove(&task_key);
                    if e.document_epoch != epoch {
                        return;
                    }
                    if let Ok(formula) = &result {
                        e.inline_math.bytes += formula.bytes;
                    }
                    if let Some((_, Ok(old))) = e.inline_math.cache.push(task_key, result) {
                        e.inline_math.bytes -= old.bytes;
                    }
                    while e.inline_math.bytes > 16 * 1024 * 1024 {
                        if let Some((_, Ok(old))) = e.inline_math.cache.pop_lru() {
                            e.inline_math.bytes -= old.bytes;
                            e.inline_math.stats.evict();
                        } else if e.inline_math.cache.is_empty() {
                            break;
                        }
                    }
                    e.inline_math.stats.entries = e.inline_math.cache.len();
                    e.inline_math.stats.bytes = e.inline_math.bytes;
                    e.inline_math.ready = Arc::new(
                        e.inline_math
                            .cache
                            .iter()
                            .filter_map(|(k, v)| v.as_ref().ok().map(|v| (k.clone(), v.clone())))
                            .collect(),
                    );
                    e.inline_math.epoch = e.inline_math.epoch.wrapping_add(1);
                    cx.notify();
                })
                .ok();
            });
            self.inline_math.tasks.insert(key, task);
        }
    }
}

fn render(key: &FormulaKey) -> Result<Arc<Formula>, String> {
    let rendered = antheia_math::render_inline_svg(
        &key.latex,
        f32::from_bits(key.font_size) as f64 * 0.75,
        key.color,
    )?;
    let (mut rgba, scale) = crate::media::raster_svg(&rendered.svg, 1024)?;
    let (w, h) = rgba.dimensions();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let bytes = rgba.len();
    Ok(Arc::new(Formula {
        image: Arc::new(RenderImage::new([image::Frame::new(rgba)])),
        width: w as f32 / scale,
        height: h as f32 / scale,
        baseline: h as f32 / scale * rendered.baseline_ratio as f32,
        bytes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_fraction_has_pixels_and_a_valid_baseline() {
        let formula = render(&key(r"\frac{x^2}{y}", 16.0, [230, 230, 230])).unwrap();
        assert!(formula.width > 4.0 && formula.height > 4.0);
        assert!(formula.baseline > 0.0 && formula.baseline < formula.height);
        assert!(
            formula
                .image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] > 0)
        );
    }
}
