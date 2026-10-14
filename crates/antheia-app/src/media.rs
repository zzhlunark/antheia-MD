use std::{
    collections::HashMap,
    io::Cursor,
    num::NonZeroUsize,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use antheia_markdown::BlockKind;
use gpui::{Context, RenderImage, Task};
use lru::LruCache;

use crate::editor::{Editor, ViewMode};

const CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 2048;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Source {
    Math(String),
    Mermaid(String),
    Image(PathBuf),
    Svg(PathBuf),
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Key {
    source: Source,
    width: u32,
    font_size: u32,
    color: [u8; 3],
    dark: bool,
}

pub struct Bitmap {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    bytes: usize,
}

struct Entry {
    key: Key,
    width: f32,
    height: f32,
}

fn block_source(
    block: &antheia_markdown::Block,
    block_text: &str,
    base: &std::path::Path,
) -> Option<Source> {
    match &block.kind {
        BlockKind::MathBlock => Some(Source::Math(block.literal.clone())),
        #[cfg(feature = "mermaid")]
        BlockKind::Mermaid => Some(Source::Mermaid(block.literal.clone())),
        BlockKind::Paragraph if block_text.trim_start().starts_with("![") => {
            antheia_markdown::standalone_image(block_text).and_then(|path| {
                if path.contains("://") || path.starts_with("data:") {
                    return None;
                }
                let full = base.join(path);
                if full.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("svg")) {
                    Some(Source::Svg(full))
                } else { Some(Source::Image(full)) }
            })
        }
        _ => None,
    }
}

pub struct MediaState {
    cache: LruCache<Key, Result<Arc<Bitmap>, String>>,
    entries: HashMap<usize, Entry>,
    requests: HashMap<Key, Task<()>>,
    bytes: usize,
    generation: u64,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            cache: LruCache::new(NonZeroUsize::new(128).unwrap()),
            entries: HashMap::new(),
            requests: HashMap::new(),
            bytes: 0,
            generation: u64::MAX,
        }
    }
}

impl MediaState {
    fn insert(&mut self, key: Key, value: Result<Arc<Bitmap>, String>) {
        if let Ok(image) = &value {
            self.bytes += image.bytes;
        }
        if let Some((_, Ok(old))) = self.cache.push(key, value) {
            self.bytes -= old.bytes;
        }
        while self.bytes > CACHE_BYTES {
            if let Some((_, Ok(old))) = self.cache.pop_lru() {
                self.bytes -= old.bytes;
            } else if self.cache.is_empty() {
                break;
            }
        }
    }

    pub fn bitmap(&self, owner: usize) -> Option<Arc<Bitmap>> {
        let key = &self.entries.get(&owner)?.key;
        self.cache.peek(key)?.as_ref().ok().cloned()
    }

    pub fn is_displayed(&self, owner: usize, active: Option<usize>, mode: ViewMode) -> bool {
        mode != ViewMode::Source && active != Some(owner) && self.bitmap(owner).is_some()
    }
}

impl Editor {
    pub fn sync_media_heights(&mut self) {
        let generation = self.doc.generation();
        if self.media.generation != generation {
            // 文本编辑会重排块下标；未改动的媒体高度必须迁移，否则滚动位置会跳变。
            let previous: HashMap<_, _> = self
                .media
                .entries
                .drain()
                .map(|(_, entry)| (entry.key.source.clone(), entry))
                .collect();
            if !previous.is_empty() {
                let base = self
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .unwrap_or(std::path::Path::new("."));
                for (owner, block) in self.doc.block_doc().blocks.iter().enumerate() {
                    if let Some(source) = block_source(block, &self.doc.source_range(block.src.clone()), base)
                        && let Some(old) = previous.get(&source)
                    {
                        self.media.entries.insert(
                            owner,
                            Entry {
                                key: old.key.clone(),
                                width: old.width,
                                height: old.height,
                            },
                        );
                    }
                }
            }
            self.media.requests.clear();
            self.media.generation = generation;
        }
        let active = self.doc.active_block();
        let mut heights = Vec::new();
        if self.view_mode != ViewMode::Source {
            for (&owner, entry) in &self.media.entries {
                if active == Some(owner) {
                    continue;
                }
                if self.media.bitmap(owner).is_none() {
                    continue;
                }
                let Some(block) = self.doc.block_doc().blocks.get(owner) else {
                    continue;
                };
                let lo = self
                    .doc
                    .layout()
                    .units
                    .partition_point(|u| u.src_start + u.byte_len < block.src.start);
                let scale = (self.content_width / entry.width).min(1.0);
                let mut first = true;
                for unit in self.doc.layout().units.iter().skip(lo) {
                    if unit.src_start > block.src.end {
                        break;
                    }
                    if unit.owner != owner {
                        continue;
                    }
                    for line in unit.line_start..unit.line_start + unit.line_count {
                        heights.push((
                            line,
                            if first {
                                entry.height * scale + 16.0
                            } else {
                                0.0
                            },
                        ));
                        first = false;
                    }
                }
            }
        }
        heights.sort_unstable_by_key(|(line, _)| *line);
        self.doc.set_display_heights(&heights);
    }

    /// 为可见块请求媒体。返回值表示本帧是否新增/变更了 `entries`
    /// （缓存命中的块会立刻拿到尺寸）—— 调用方据此决定要不要再同步一次
    /// 高度，避免每帧把同一份高度表重复算两遍。
    pub fn request_visible_media(&mut self, owners: &[usize], cx: &mut Context<Self>) -> bool {
        if self.view_mode == ViewMode::Source {
            return false;
        }
        let mut entries_changed = false;
        let color = self.theme.text;
        let epoch = self.document_epoch;
        let revision = self.doc.revision();
        for &owner in owners {
            let Some(block) = self.doc.block_doc().blocks.get(owner) else {
                continue;
            };
            let base = self
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .unwrap_or(std::path::Path::new("."));
            let source = block_source(block, &self.doc.source_range(block.src.clone()), base);
            let Some(source) = source else {
                continue;
            };
            let key = Key {
                source,
                width: self.content_width.ceil().clamp(1.0, MAX_SIDE as f32) as u32,
                font_size: self.theme.typography.body_size.to_bits(),
                color: [color.r, color.g, color.b],
                dark: self.theme.appearance == antheia_theme::Appearance::Dark,
            };
            if self
                .media
                .entries
                .get(&owner)
                .is_some_and(|entry| entry.key != key)
            {
                self.media.entries.remove(&owner);
                entries_changed = true;
            }
            if let Some(result) = self.media.cache.get(&key) {
                if let Ok(bitmap) = result {
                    if self.media.entries.get(&owner).is_none() {
                        self.media.entries.insert(
                            owner,
                            Entry {
                                key: key.clone(),
                                width: bitmap.width,
                                height: bitmap.height,
                            },
                        );
                        entries_changed = true;
                    }
                }
                continue;
            }
            if self.media.requests.contains_key(&key) || self.media.requests.len() >= 2 {
                continue;
            }
            let task_key = key.clone();
            let task = cx.spawn(async move |this, cx| {
                gpui::Timer::after(std::time::Duration::from_millis(180)).await;
                let work_key = task_key.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        std::panic::catch_unwind(|| render(&work_key))
                            .unwrap_or_else(|_| Err("Media render failed".into()))
                    })
                    .await;
                this.update(cx, |e, cx| {
                    e.media.requests.remove(&task_key);
                    if e.document_epoch != epoch || e.doc.revision() != revision {
                        return;
                    }
                    e.media.insert(task_key, result);
                    cx.notify();
                })
                .ok();
            });
            self.media.requests.insert(key, task);
        }
        entries_changed
    }
}

fn render(key: &Key) -> Result<Arc<Bitmap>, String> {
    let (rgba, scale) = match &key.source {
        Source::Math(latex) => {
            let svg = antheia_math::render_svg(
                latex,
                f32::from_bits(key.font_size) as f64 * 1.25,
                key.color,
            )?;
            raster_svg(&svg, key.width)?
        }
        Source::Mermaid(source) => {
            #[cfg(feature = "mermaid")]
            {
                if source.len() > 64 * 1024 {
                    return Err("Diagram exceeds 64 KiB".into());
                }
                let theme = if key.dark { "dark" } else { "default" };
                let source = format!(
                    "---\nconfig:\n  theme: {theme}\n  htmlLabels: false\n  flowchart:\n    htmlLabels: false\n---\n{source}"
                );
                let control = merman::OperationControl::new()
                    .with_deadline(std::time::Duration::from_secs(2));
                let output = merman::Renderer::new()
                    .render(merman::RenderRequest::svg(
                        &source,
                        control,
                        merman::SvgRequest::default(),
                    ))
                    .map_err(|e| e.to_string())?;
                let merman::RenderOutput::Svg(Some(output)) = output else {
                    return Err("No diagram".into());
                };
                raster_svg(output.svg(), key.width)?
            }
            #[cfg(not(feature = "mermaid"))]
            {
                let _ = source;
                return Err("Mermaid feature is disabled".into());
            }
        }
        Source::Image(path) => {
            let bytes =
                antheia_io::read_asset(path, 32 * 1024 * 1024).map_err(|e| e.to_string())?;
            let mut reader = image::ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16384);
            limits.max_image_height = Some(16384);
            limits.max_alloc = Some(64 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|e| e.to_string())?;
            (image.thumbnail(key.width, MAX_SIDE).to_rgba8(), 1.0)
        }
        Source::Svg(path) => {
            let svg = antheia_io::read_asset(path, 8 * 1024 * 1024).map_err(|e| e.to_string())?;
            let svg = String::from_utf8(svg).map_err(|e| e.to_string())?;
            raster_svg(&svg, key.width)?
        }
    };
    let (width, height) = rgba.dimensions();
    let mut rgba = rgba;
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let bytes = rgba.len();
    Ok(Arc::new(Bitmap {
        image: Arc::new(RenderImage::new([image::Frame::new(rgba)])),
        width: width as f32 / scale,
        height: height as f32 / scale,
        bytes,
    }))
}

pub(crate) fn raster_svg(svg: &str, max_width: u32) -> Result<(image::RgbaImage, f32), String> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let options = resvg::usvg::Options {
        fontdb: FONTS
            .get_or_init(|| {
                let mut db = resvg::usvg::fontdb::Database::new();
                db.load_system_fonts();
                Arc::new(db)
            })
            .clone(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let scale = (max_width as f32 * 2.0 / size.width())
        .min(MAX_SIDE as f32 / size.width())
        .min(MAX_SIDE as f32 / size.height())
        .min(2.0);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err("Rendered media is too large".into());
    }
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("Image allocation failed")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut bytes = pixmap.take();
    // tiny-skia 的 RGBA 已预乘 alpha；GPUI 的图片通道接收未预乘 BGRA。
    for pixel in bytes.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        if alpha > 0 {
            for c in &mut pixel[..3] {
                *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let image = image::RgbaImage::from_raw(width, height, bytes).ok_or("Invalid image buffer")?;
    Ok((image, scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn math_raster_is_nonblank_and_bounded() {
        let key = Key {
            source: Source::Math(r"\frac{a}{b}+x^2".into()),
            width: 600,
            font_size: 16.0f32.to_bits(),
            color: [230, 220, 210],
            dark: true,
        };
        let bitmap = render(&key).unwrap();
        assert!(bitmap.width > 10.0 && bitmap.height > 10.0);
        assert!(
            bitmap
                .image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] != 0)
        );
        assert!(bitmap.bytes <= MAX_SIDE as usize * MAX_SIDE as usize * 4);
    }
    #[cfg(feature = "mermaid")]
    #[test]
    fn mermaid_raster_contains_real_pixels() {
        let key = Key {
            source: Source::Mermaid("flowchart LR\nA[Start] --> B[Done]".into()),
            width: 600,
            font_size: 16.0f32.to_bits(),
            color: [0, 0, 0],
            dark: false,
        };
        let bitmap = render(&key).unwrap();
        assert!(
            bitmap
                .image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] != 0)
        );
    }
}
