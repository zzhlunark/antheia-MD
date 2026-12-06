//! 量一份大文档解析、排版后的常驻内存：`cargo run --release --example mem -- 文件.md [倍数]`。

use std::sync::Arc;

use antheia_engine::typeset::{Color, Faux, FontKind, Measure, Metrics};
use antheia_engine::{Engine, Key, Theme};

struct Est;

impl Measure for Est {
    fn metrics(&self, _: FontKind, size: f32) -> Metrics {
        Metrics { ascent: size * 0.8, descent: size * 0.2, cell: size * 0.6, x_height: size * 0.5, cap_height: size * 0.7 }
    }
    fn measure_faux(&mut self, _: FontKind, _: Faux, size: f32, text: &str) -> f32 {
        text.chars().map(|c| if c.is_ascii() { 0.55 } else { 1.0 }).sum::<f32>() * size
    }
    fn advance_faux(&mut self, _: FontKind, _: Faux, size: f32, c: char) -> f32 {
        if c.is_ascii() { 0.55 * size } else { size }
    }
    fn ink(&mut self, _: FontKind, _: Faux, size: f32, _: char) -> Option<(f32, f32)> {
        Some((size * 0.7, size * 0.1))
    }
}

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

/// 数分配器里还占着的字节，比常驻内存准（不含分配器留着没还的空闲页）。
struct Count;
static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let n = LIVE.fetch_add(l.size() as isize, Ordering::Relaxed) + l.size() as isize;
        PEAK.fetch_max(n as usize, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static A: Count = Count;

fn live_kb() -> isize {
    LIVE.load(Ordering::Relaxed) / 1024
}

fn rss_kb() -> usize {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    s.split_whitespace().nth(1).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0) * 4
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("文件");
    let times: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(1);
    let one = std::fs::read_to_string(path).unwrap();
    let text = one.repeat(times);
    let theme = Theme {
        text: Color::hex(0x222222),
        muted: Color::hex(0x777777),
        accent: Color::hex(0x0969da),
        surface: Color::hex(0xffffff),
        dark: false,
        token: Arc::new(|_| Color::hex(0x222222)),
    };
    let base = rss_kb();
    if std::env::var_os("PARTS").is_some() {
        let l0 = live_kb();
        let b = antheia_engine::text::Buffer::new(&text);
        let l1 = live_kb();
        let md = antheia_md::parse(&text);
        let l2 = live_kb();
        let inl: usize = md.blocks.len();
        println!("实占：rope +{} KB，AST +{} KB（{inl} 块），峰值 {} KB", l1 - l0, l2 - l1, PEAK.load(Ordering::Relaxed) / 1024);
        println!("Block {} B，Inline {} B", std::mem::size_of::<antheia_md::Block>(), std::mem::size_of::<antheia_md::Inline>());
        let mut st = [0usize; 6];
        fn walk(b: &antheia_md::Block, st: &mut [usize; 6]) {
            use antheia_md::Block::*;
            let mut inl = |i: &antheia_md::Inline, st: &mut [usize; 6]| { st[0] += 1; st[1] += i.text.len(); st[2] += i.runs.len(); st[5] += i.links.iter().map(|l| l.len()).sum::<usize>(); };
            st[3] += 1;
            match b {
                Paragraph(i) | Heading(_, i) => inl(i, st),
                Code { text, .. } => st[4] += text.len(),
                Quote(_, bs) | Footnote(_, bs) => bs.iter().for_each(|b| walk(b, st)),
                List(_, items) => items.iter().for_each(|it| it.blocks.iter().for_each(|b| walk(b, st))),
                Table(_, rows, _) => rows.iter().flatten().for_each(|c| inl(c, st)),
                Details { summary, blocks, .. } => { inl(summary, st); blocks.iter().for_each(|b| walk(b, st)) }
                _ => {}
            }
        }
        md.blocks.iter().for_each(|b| walk(b, &mut st));
        println!("块 {}（含嵌套），行内 {}，文字 {} KB，样式段 {}，代码 {} KB，链接 {} KB", st[3], st[0], st[1] / 1024, st[2], st[4] / 1024, st[5] / 1024);
        drop((b, md));
        return;
    }
    let t = std::time::Instant::now();
    let mut e = Engine::new(&text, None);
    let parsed = rss_kb();
    e.live = false;
    let laid = e.layout(Key::default(), &theme, &mut Est);
    let blocks = laid.blocks.len();
    let items: usize = laid.blocks.iter().map(|(_, b)| b.items.len()).sum();
    let chars: usize = laid.blocks.iter().map(|(_, b)| b.text.len()).sum();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let done = rss_kb();
    println!("实占 {} KB（不含原文字符串），峰值 {} KB", live_kb() - (text.len() / 1024) as isize, PEAK.load(Ordering::Relaxed) / 1024);
    println!("原文 {} KB，块 {blocks}，绘制项 {items}，块文字 {} KB", text.len() / 1024, chars / 1024);
    println!("解析 +{} KB，排版 +{} KB，共 {} KB，用时 {ms:.1} ms", parsed - base, done - parsed, done - base);
}
