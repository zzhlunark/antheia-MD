//! 用编辑器的排版引擎排一份文档：不显示任何原文标记，图片先量好尺寸再排。

use std::path::Path;

use antheia_engine::typeset::{ImageSlot, Measure};
use antheia_engine::{Engine, Key, Laid, Theme};

/// 一份排好的文档和它的解析结果。
pub(crate) struct Laidout {
    pub engine: Engine,
}

impl Laidout {
    pub(crate) fn laid(&self) -> &Laid {
        self.engine.laid().expect("已排版")
    }
}

/// 按栏宽 `width`、正文字号 `base`（逻辑像素）排版 `source`；`base_dir` 是相对路径图片的起点。
pub(crate) fn lay(source: &str, base_dir: Option<&Path>, width: f32, base: f32, theme: &Theme, m: &mut dyn Measure) -> Laidout {
    let mut engine = Engine::new(source, base_dir.map(|d| d.join("_.md")));
    engine.live = false;
    engine.readonly = true;
    let mut key = Key { width, base, tall: 100_000.0, ..Key::default() };
    engine.layout(key.clone(), theme, m);
    let wanted = engine.take_wanted();
    if !wanted.is_empty() {
        for (path, _) in wanted {
            let slot = match antheia_media::load(&path) {
                Ok(d) => ImageSlot::Ready { width: d.rgba.width(), height: d.rgba.height(), density: d.density },
                Err(_) => ImageSlot::Failed,
            };
            engine.set_image(path, slot);
        }
        key.images += 1;
        engine.layout(key, theme, m);
    }
    Laidout { engine }
}
