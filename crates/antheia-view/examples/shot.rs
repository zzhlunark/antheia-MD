//! 无头截图：用 cpui 的离屏目标把一篇 Markdown 画成 PNG，检查排版与绘制。
//!
//! `cargo run -p antheia-view --example shot -- 文件.md 输出.png [滚动像素]`

use antheia_view::{DocEditor, Fonts};
use cpui::{App, Context, Frame, Offscreen, Rect, Sizing, Theme, Ui};

struct Shot {
    editor: DocEditor,
}

impl App for Shot {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.editor.show(ui, 1, Sizing::FILL, Sizing::FILL);
    }

    fn paint(&mut self, _tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        self.editor.paint(frame, rect);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("读不到文件");
    let scroll: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let fonts = Fonts {
        prose: vec!["Noto Sans CJK SC".into(), "DejaVu Sans".into()],
        mono: vec!["DejaVu Sans Mono".into()],
        math: vec![],
        ui: vec![],
    };
    let mut target = Offscreen::with_fonts(1000.0, 800.0, 1.0, &fonts.font_set()).expect("离屏目标");
    let mut ctx = Context::new(Theme::light());
    let mut app = Shot { editor: DocEditor::new(&text, Some(args[1].clone().into())) };
    app.editor.focus();
    let t = std::time::Instant::now();
    ctx.frame(&mut target, &mut app);
    let first = t.elapsed();
    app.editor.scroll_y = scroll;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut app);
    }
    let t = std::time::Instant::now();
    app.editor.scroll_y = scroll + 1.0;
    ctx.frame(&mut target, &mut app);
    eprintln!("首帧 {first:?}，滚动一帧 {:?}", t.elapsed());
    let s = target.snapshot();
    let mut img = image::RgbaImage::new(s.width, s.height);
    for (i, p) in s.pixels.iter().enumerate() {
        let (x, y) = (i as u32 % s.width, i as u32 / s.width);
        img.put_pixel(x, y, image::Rgba([(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]));
    }
    img.save(&args[2]).expect("写 PNG");
}
